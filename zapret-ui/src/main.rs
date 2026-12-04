#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod backend;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

use backend::{
    add_user_domain, apply_rust_game_fix, benchmark_detailed, benchmark_with_groups,
    check_app_update_fast, cleanup_old_self_update, detect_conflicts, download_and_apply_app_update_with_progress,
    download_latest_zapret, ensure_all_blocked_sites_enabled, find_zapret_dir, get_game_filter,
    get_ipset_mode, has_winws2_binary, has_winws_binary, is_another_instance_running,
    is_autostart_enabled,
    is_winws_running, list_strategies, list_user_domains, load_quick_check_targets,
    load_scan_targets, remove_user_domain, scan_all_strategies, set_autostart, set_game_filter,
    set_ipset_mode, start_zapret, stop_zapret, test_single_domain, update_ipset_list, AppConfig,
    AppUpdateEvent, AppUpdateInfo, CachedScanResult, GameFilterMode, IpsetMode, ScanEvent,
    StrategyResult, StrategyStatus, UpdateCheckOutcome, DISPLAY_VERSION,
};
use chrono::Local;
use eframe::egui::{
    self, Align, Color32, FontData, FontDefinitions, FontFamily, Frame, Id, Layout, Margin, Pos2,
    Rect, RichText, Rounding, Sense, Stroke, TextureHandle, TextureOptions, Ui, Vec2,
};
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon as TrayIconData, MouseButton, TrayIcon, TrayIconBuilder, TrayIconEvent};

// Color tokens
const BG_CANVAS: Color32 = Color32::from_rgb(8, 12, 20);
const BG_SIDEBAR: Color32 = Color32::from_rgb(12, 18, 30);
const BG_CARD: Color32 = Color32::from_rgb(17, 24, 39);
const BG_CARD_ALT: Color32 = Color32::from_rgb(22, 31, 49);
const BG_TRACK: Color32 = Color32::from_rgb(10, 15, 26);
const BORDER_SUBTLE: Color32 = Color32::from_rgb(33, 45, 69);
const BORDER_BRIGHT: Color32 = Color32::from_rgb(51, 68, 102);

const TEXT_PRIMARY: Color32 = Color32::from_rgb(248, 250, 252);
const TEXT_SECONDARY: Color32 = Color32::from_rgb(148, 163, 184);
const TEXT_MUTED: Color32 = Color32::from_rgb(100, 116, 139);

const ACCENT_EMERALD: Color32 = Color32::from_rgb(16, 185, 129);
const ACCENT_EMERALD_LT: Color32 = Color32::from_rgb(52, 211, 153);
const ACCENT_EMERALD_DARK: Color32 = Color32::from_rgb(2, 44, 34);
const ACCENT_INDIGO: Color32 = Color32::from_rgb(99, 102, 241);
const ACCENT_INDIGO_LT: Color32 = Color32::from_rgb(129, 140, 248);
const ACCENT_AMBER: Color32 = Color32::from_rgb(245, 158, 11);
const ACCENT_ROSE: Color32 = Color32::from_rgb(239, 68, 68);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Dashboard,
    Strategies,
    Settings,
    Logs,
}

fn make_tray_rgba(running: bool) -> TrayIconData {
    let size = 32u32;
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    let center = (size as f32 - 1.0) / 2.0;

    let (fr, fg, fb) = if running {
        (16u8, 185u8, 129u8)
    } else {
        (239u8, 68u8, 68u8)
    };

    for y in 0..size {
        for x in 0..size {
            let dx = x as f32 - center;
            let dy = y as f32 - center;
            let dist = (dx * dx + dy * dy).sqrt();
            let idx = ((y * size + x) * 4) as usize;
            if dist <= 14.5 && dist >= 11.2 {
                rgba[idx] = fr;
                rgba[idx + 1] = fg;
                rgba[idx + 2] = fb;
                rgba[idx + 3] = 255;
            } else if dist < 11.2 && dist >= 7.0 {
                rgba[idx] = 12;
                rgba[idx + 1] = 18;
                rgba[idx + 2] = 30;
                rgba[idx + 3] = 255;
            } else if dist < 7.0 {
                rgba[idx] = fr;
                rgba[idx + 1] = fg;
                rgba[idx + 2] = fb;
                rgba[idx + 3] = 255;
            }
        }
    }
    TrayIconData::from_rgba(rgba, size, size).expect("tray icon rgba")
}

fn load_logo_texture(ctx: &egui::Context) -> Option<TextureHandle> {
    let bytes = include_bytes!("../assets/zapret.png");
    let img = image::load_from_memory(bytes).ok()?.into_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    let color_img = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
    Some(ctx.load_texture("zapret_logo", color_img, TextureOptions::LINEAR))
}

fn configure_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let windir = std::env::var_os("WINDIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let fonts_dir = windir.join("Fonts");

    let mut prop_names = Vec::new();
    if let Ok(bytes) = std::fs::read(fonts_dir.join("segoeui.ttf")) {
        fonts
            .font_data
            .insert("segoe_ui".to_owned(), FontData::from_owned(bytes).into());
        prop_names.push("segoe_ui".to_owned());
    }
    if let Ok(bytes) = std::fs::read(fonts_dir.join("seguisym.ttf")) {
        fonts
            .font_data
            .insert("segoe_sym".to_owned(), FontData::from_owned(bytes).into());
        prop_names.push("segoe_sym".to_owned());
    }

    if !prop_names.is_empty() {
        if let Some(list) = fonts.families.get_mut(&FontFamily::Proportional) {
            for (i, name) in prop_names.into_iter().enumerate() {
                list.insert(i, name);
            }
        }
    }

    if let Ok(bytes) = std::fs::read(fonts_dir.join("consola.ttf")) {
        fonts
            .font_data
            .insert("consolas".to_owned(), FontData::from_owned(bytes).into());
        if let Some(list) = fonts.families.get_mut(&FontFamily::Monospace) {
            list.insert(0, "consolas".to_owned());
        }
    }

    ctx.set_fonts(fonts);
}

fn detect_engine_label(zapret_dir: Option<&Path>) -> &'static str {
    if let Some(dir) = zapret_dir {
        if dir.join("bin").join("winws2.exe").is_file() {
            return "winws2.exe (Zapret 2)";
        }
        if dir.join("bin").join("winws.exe").is_file() {
            return "winws.exe (Zapret 1)";
        }
    }
    "Не найден"
}

fn draw_nav_vector_icon(painter: &egui::Painter, rect: Rect, tab: Tab, color: Color32) {
    let c = rect.center();
    let s = Stroke::new(1.7_f32, color);
    match tab {
        Tab::Dashboard => {
            // Shield outline
            let w = rect.width() * 0.40;
            let h = rect.height() * 0.44;
            let pts = vec![
                Pos2::new(c.x, c.y - h),
                Pos2::new(c.x + w, c.y - h * 0.55),
                Pos2::new(c.x + w * 0.72, c.y + h * 0.48),
                Pos2::new(c.x, c.y + h),
                Pos2::new(c.x - w * 0.72, c.y + h * 0.48),
                Pos2::new(c.x - w, c.y - h * 0.55),
            ];
            painter.add(egui::Shape::closed_line(pts, s));
        }
        Tab::Strategies => {
            // Lightning bolt
            let dx = rect.width() * 0.34;
            let dy = rect.height() * 0.44;
            let pts = vec![
                Pos2::new(c.x + dx * 0.25, c.y - dy),
                Pos2::new(c.x - dx, c.y + dy * 0.08),
                Pos2::new(c.x + dx * 0.05, c.y + dy * 0.08),
                Pos2::new(c.x - dx * 0.25, c.y + dy),
                Pos2::new(c.x + dx, c.y - dy * 0.08),
                Pos2::new(c.x - dx * 0.05, c.y - dy * 0.08),
            ];
            painter.add(egui::Shape::closed_line(pts, s));
        }
        Tab::Settings => {
            // Three horizontal sliders
            let half = rect.width() * 0.38;
            for (row_idx, offset_x) in [(-0.28, -0.15), (0.0, 0.18), (0.28, -0.05)] {
                let y = c.y + rect.height() * row_idx;
                painter.line_segment([Pos2::new(c.x - half, y), Pos2::new(c.x + half, y)], s);
                painter.circle_filled(Pos2::new(c.x + rect.width() * offset_x, y), 2.5, color);
            }
        }
        Tab::Logs => {
            // Terminal frame + >_
            let r = Rect::from_center_size(c, Vec2::splat(rect.width() * 0.76));
            painter.rect_stroke(r, 3.0, s);
            painter.line_segment(
                [
                    Pos2::new(c.x - 4.0, c.y - 2.5),
                    Pos2::new(c.x - 1.0, c.y),
                ],
                s,
            );
            painter.line_segment(
                [
                    Pos2::new(c.x - 4.0, c.y + 2.5),
                    Pos2::new(c.x - 1.0, c.y),
                ],
                s,
            );
            painter.line_segment(
                [
                    Pos2::new(c.x + 1.0, c.y + 2.5),
                    Pos2::new(c.x + 4.5, c.y + 2.5),
                ],
                s,
            );
        }
    }
}

fn draw_power_glyph(painter: &egui::Painter, center: Pos2, radius: f32, color: Color32) {
    let stroke = Stroke::new(2.1_f32, color);
    let steps = 22usize;
    let start_angle = -std::f32::consts::FRAC_PI_2 + 0.55;
    let end_angle = -std::f32::consts::FRAC_PI_2 + std::f32::consts::TAU - 0.55;
    let pts: Vec<Pos2> = (0..=steps)
        .map(|i| {
            let t = i as f32 / steps as f32;
            let a = start_angle + (end_angle - start_angle) * t;
            Pos2::new(center.x + radius * a.cos(), center.y + radius * a.sin())
        })
        .collect();
    painter.add(egui::Shape::line(pts, stroke));
    painter.line_segment(
        [
            Pos2::new(center.x, center.y - radius * 1.15),
            Pos2::new(center.x, center.y - radius * 0.10),
        ],
        stroke,
    );
}

fn lerp_u8(a: u8, b: u8, t: f32) -> u8 {
    let t = t.clamp(0.0, 1.0);
    (a as f32 + (b as f32 - a as f32) * t).round() as u8
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(
        lerp_u8(a.r(), b.r(), t),
        lerp_u8(a.g(), b.g(), t),
        lerp_u8(a.b(), b.b(), t),
        lerp_u8(a.a(), b.a(), t),
    )
}

fn ease_out_cubic(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv
}

fn draw_spinner(painter: &egui::Painter, center: Pos2, radius: f32, time: f32, color: Color32) {
    let angle_start = time * 5.2;
    let arc_len = std::f32::consts::PI * 1.35;
    let steps = 16usize;
    let pts: Vec<Pos2> = (0..=steps)
        .map(|i| {
            let a = angle_start + (i as f32 / steps as f32) * arc_len;
            Pos2::new(center.x + radius * a.cos(), center.y + radius * a.sin())
        })
        .collect();
    painter.add(egui::Shape::line(pts, Stroke::new(2.0_f32, color)));
}

fn draw_wave_activity(painter: &egui::Painter, rect: Rect, time: f32, activity: f32, color: Color32) {
    let bars = 10usize;
    let bar_w = 3.0_f32;
    let gap = 4.0_f32;
    let total_w = bars as f32 * bar_w + (bars - 1) as f32 * gap;
    let start_x = rect.center().x - total_w * 0.5;
    for i in 0..bars {
        let phase = time * 4.5 - i as f32 * 0.55;
        let wave = (phase.sin() * 0.5 + 0.5) * 0.7 + 0.3;
        let h = (2.5 + wave * (rect.height() - 4.0) * activity).max(2.5);
        let x = start_x + i as f32 * (bar_w + gap);
        let y = rect.bottom() - h;
        let col = Color32::from_rgba_unmultiplied(
            color.r(),
            color.g(),
            color.b(),
            (90.0 + 145.0 * activity * wave) as u8,
        );
        painter.rect_filled(
            Rect::from_min_size(Pos2::new(x, y), Vec2::new(bar_w, h)),
            1.5,
            col,
        );
    }
}

fn badge_pill(ui: &mut Ui, text: &str, fg: Color32, bg: Color32, border: Color32) {
    let font_id = egui::FontId::proportional(11.5);
    let galley = ui.fonts(|f| f.layout_no_wrap(text.to_string(), font_id, fg));
    let size = Vec2::new(galley.size().x + 20.0, galley.size().y + 8.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter();
    p.rect(rect, 99.0, bg, Stroke::new(1.0_f32, border));
    p.galley(rect.min + Vec2::new(10.0, 4.0), galley, fg);
}

struct ZapretApp {
    config: AppConfig,
    zapret_dir: Option<PathBuf>,
    tab: Tab,
    running: bool,
    active_strategy: String,
    last_status_check: Instant,
    tab_anim_start: Instant,
    tab_slide_dir: f32,
    ping_anim_start: Option<Instant>,
    last_interaction: Instant,
    logo_tex: Option<TextureHandle>,

    // Strategies & Scan
    strategies: Vec<StrategyResult>,
    strategy_filter: String,
    is_scanning: bool,
    scan_progress: (usize, usize),
    scan_current_name: String,
    scan_rx: Option<Receiver<ScanEvent>>,
    scan_cancel: Arc<AtomicBool>,

    // Quick Ping
    is_pinging: bool,
    ping_rx: Option<Receiver<Vec<(String, Option<f64>)>>>,
    last_ping_summary: String,
    last_ping_details: Vec<(String, Option<f64>)>,

    // Zapret downloader
    is_downloading: bool,
    download_rx: Option<Receiver<Result<PathBuf, String>>>,

    // App self-updater
    is_checking_update: bool,
    update_check_silent: bool,
    last_update_check: Instant,
    update_check_rx: Option<Receiver<Result<UpdateCheckOutcome, String>>>,
    available_update: Option<AppUpdateInfo>,
    update_status_text: String,
    is_updating_app: bool,
    app_update_rx: Option<Receiver<AppUpdateEvent>>,
    app_update_progress: Option<(u64, Option<u64>)>,
    app_update_error: Option<String>,
    pending_restart_exit_at: Option<Instant>,
    running_before_scan: bool,
    strategy_before_scan: String,

    // Settings state
    game_filter: GameFilterMode,
    gf_tcp: String,
    gf_udp: String,
    ipset_mode: IpsetMode,
    autostart: bool,
    custom_domain_input: String,
    user_domains: Vec<String>,
    is_testing_domain: bool,
    domain_test_rx: Option<Receiver<Result<(String, f64), String>>>,
    domain_test_status: Option<(bool, String)>,

    // Conflicts & Watchdog
    conflicts: Vec<String>,
    conflicts_rx: Option<Receiver<Vec<String>>>,
    watchdog_last_check: Instant,
    watchdog_rx: Option<Receiver<usize>>,
    watchdog_fail_streak: u8,

    // Logs
    logs: Vec<String>,
    copied_log_until: Option<Instant>,

    // Tray
    tray_icon: Option<TrayIcon>,
    tray_toggle_item: MenuItem,
    tray_strategy_submenu: Submenu,
    tray_strategy_items: Vec<(tray_icon::menu::MenuId, String)>,
    tray_toggle_id: tray_icon::menu::MenuId,
    tray_scan_id: tray_icon::menu::MenuId,
    tray_show_id: tray_icon::menu::MenuId,
    tray_exit_id: tray_icon::menu::MenuId,
    allow_exit: bool,
}

impl ZapretApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        cleanup_old_self_update();
        configure_fonts(&cc.egui_ctx);
        Self::configure_style(&cc.egui_ctx);
        let logo_tex = load_logo_texture(&cc.egui_ctx);

        let config = AppConfig::load();
        let zapret_dir = find_zapret_dir(if config.zapret_dir.is_empty() {
            None
        } else {
            Some(config.zapret_dir.as_str())
        });

        let running = is_winws_running();
        let active_strategy = config.last_strategy.clone();

        let (game_filter, gf_tcp, gf_udp) = zapret_dir
            .as_deref()
            .map(get_game_filter)
            .unwrap_or((GameFilterMode::Disabled, "1024-65535".into(), "1024-65535".into()));

        let ipset_mode = zapret_dir
            .as_deref()
            .map(get_ipset_mode)
            .unwrap_or(IpsetMode::Loaded);

        let autostart = is_autostart_enabled();

        let menu = Menu::new();
        let item_toggle = MenuItem::new(
            if running { "Выключить Запрет" } else { "Включить Запрет" },
            true,
            None,
        );
        let item_scan = MenuItem::new("Скан самых быстрых путей", true, None);
        let strategy_submenu = Submenu::new("Выбрать стратегию", true);
        let item_show = MenuItem::new("Открыть окно", true, None);
        let item_exit = MenuItem::new("Выход", true, None);

        let tray_toggle_id = item_toggle.id().clone();
        let tray_scan_id = item_scan.id().clone();
        let tray_show_id = item_show.id().clone();
        let tray_exit_id = item_exit.id().clone();

        let _ = menu.append(&item_toggle);
        let _ = menu.append(&item_scan);
        let _ = menu.append(&strategy_submenu);
        let _ = menu.append(&PredefinedMenuItem::separator());
        let _ = menu.append(&item_show);
        let _ = menu.append(&item_exit);

        let tray_icon = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("Zapret Control")
            .with_icon(make_tray_rgba(running))
            .build()
            .ok();

        let mut app = Self {
            config,
            zapret_dir: zapret_dir.clone(),
            tab: Tab::Dashboard,
            running,
            active_strategy: active_strategy.clone(),
            last_status_check: Instant::now(),
            tab_anim_start: Instant::now() - Duration::from_secs(1),
            tab_slide_dir: 1.0,
            ping_anim_start: None,
            last_interaction: Instant::now(),
            logo_tex,
            strategies: Vec::new(),
            strategy_filter: String::new(),
            is_scanning: false,
            scan_progress: (0, 0),
            scan_current_name: String::new(),
            scan_rx: None,
            scan_cancel: Arc::new(AtomicBool::new(false)),
            is_pinging: false,
            ping_rx: None,
            last_ping_summary: "Ещё не проверялся".to_string(),
            last_ping_details: Vec::new(),
            is_downloading: false,
            download_rx: None,
            is_checking_update: false,
            update_check_silent: true,
            last_update_check: Instant::now(),
            update_check_rx: None,
            available_update: None,
            update_status_text: format!("Текущая версия: v{DISPLAY_VERSION}"),
            is_updating_app: false,
            app_update_rx: None,
            app_update_progress: None,
            app_update_error: None,
            pending_restart_exit_at: None,
            running_before_scan: running,
            strategy_before_scan: active_strategy,
            game_filter,
            gf_tcp,
            gf_udp,
            ipset_mode,
            autostart,
            custom_domain_input: String::new(),
            user_domains: zapret_dir
                .as_deref()
                .map(list_user_domains)
                .unwrap_or_default(),
            is_testing_domain: false,
            domain_test_rx: None,
            domain_test_status: None,
            conflicts: Vec::new(),
            conflicts_rx: None,
            watchdog_last_check: Instant::now(),
            watchdog_rx: None,
            watchdog_fail_streak: 0,
            logs: Vec::new(),
            copied_log_until: None,
            tray_icon,
            tray_toggle_item: item_toggle,
            tray_strategy_submenu: strategy_submenu,
            tray_strategy_items: Vec::new(),
            tray_toggle_id,
            tray_scan_id,
            tray_show_id,
            tray_exit_id,
            allow_exit: false,
        };

        if let Some(ref dir) = app.zapret_dir.clone() {
            app.log(format!("Найдена папка zapret: {}", dir.display()));
            if !app.config.unlock_all_sites_applied {
                if let Ok(changed) = ensure_all_blocked_sites_enabled(dir) {
                    app.config.unlock_all_sites_applied = true;
                    app.config.save();
                    app.ipset_mode = get_ipset_mode(dir);
                    app.user_domains = list_user_domains(dir);
                    if changed {
                        app.log("🌐 Включён обход всех заблокированных сайтов (IPSet Any + доп. список)".to_string());
                    }
                }
            }
            app.reload_strategies();
            if !has_winws2_binary(dir) {
                app.log("⚡ Обнаружен Zapret 1 — автоматически обновляю движок до Zapret 2 (winws2.exe)...");
                app.start_download_zapret();
            } else if app.config.auto_start_zapret && !app.running {
                let strat = app.active_strategy.clone();
                app.log(format!("Автозапуск Запрета ({strat})..."));
                app.apply_strategy(&strat);
            }
        } else {
            app.log("⚠ Папка zapret не найдена — автоматически скачиваю последний релиз с GitHub...");
            app.start_download_zapret();
        }
        app.start_check_app_update(true);
        app.start_conflict_check();
        app
    }

    fn configure_style(ctx: &egui::Context) {
        let mut style = (*ctx.style()).clone();
        style.spacing.item_spacing = Vec2::new(10.0, 10.0);
        style.spacing.button_padding = Vec2::new(12.0, 7.0);
        style.spacing.scroll.bar_width = 8.0;

        let mut visuals = egui::Visuals::dark();
        visuals.panel_fill = BG_CANVAS;
        visuals.window_fill = BG_CANVAS;
        visuals.extreme_bg_color = BG_TRACK;
        visuals.faint_bg_color = Color32::from_rgb(14, 20, 34);
        visuals.widgets.noninteractive.bg_fill = BG_CARD;
        visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
        visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);

        visuals.widgets.inactive.bg_fill = BG_CARD_ALT;
        visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
        visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(226, 232, 240));
        visuals.widgets.inactive.rounding = Rounding::same(9.0);

        visuals.widgets.hovered.bg_fill = Color32::from_rgb(36, 49, 75);
        visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, BORDER_BRIGHT);
        visuals.widgets.hovered.rounding = Rounding::same(9.0);

        visuals.widgets.active.bg_fill = Color32::from_rgb(47, 63, 97);
        visuals.widgets.active.rounding = Rounding::same(9.0);

        visuals.selection.bg_fill = ACCENT_INDIGO;
        visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT_INDIGO_LT);
        style.visuals = visuals;
        ctx.set_style(style);
    }

    fn switch_tab(&mut self, next: Tab) {
        if self.tab != next {
            let ord = |t: Tab| match t {
                Tab::Dashboard => 0,
                Tab::Strategies => 1,
                Tab::Settings => 2,
                Tab::Logs => 3,
            };
            self.tab_slide_dir = if ord(next) > ord(self.tab) { 1.0 } else { -1.0 };
            self.tab = next;
            self.tab_anim_start = Instant::now();
            self.last_interaction = Instant::now();
        }
    }

    fn log(&mut self, msg: impl Into<String>) {
        let ts = Local::now().format("%H:%M:%S");
        self.logs.push(format!("[{ts}] {}", msg.into()));
        if self.logs.len() > 250 {
            self.logs.remove(0);
        }
    }

    fn reload_strategies(&mut self) {
        self.strategies.clear();
        let Some(ref dir) = self.zapret_dir else {
            return;
        };
        for path in list_strategies(dir) {
            let name = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string();
            let cached = self.config.scan_results.get(&name);
            let (status, passed, total, avg_ping_ms, discord_ok, youtube_ok, error_msg) =
                if let Some(c) = cached {
                    let st = match c.status.as_str() {
                        "ok" => StrategyStatus::Ok,
                        "partial" => StrategyStatus::Partial,
                        "failed" => StrategyStatus::Failed,
                        "error" => StrategyStatus::Error,
                        _ => StrategyStatus::Pending,
                    };
                    (
                        st,
                        c.passed,
                        c.total,
                        c.avg_ping_ms,
                        c.discord_ok,
                        c.youtube_ok,
                        c.error_msg.clone(),
                    )
                } else {
                    (StrategyStatus::Pending, 0, 0, None, None, None, String::new())
                };
            self.strategies.push(StrategyResult {
                name,
                status,
                passed,
                total,
                avg_ping_ms,
                discord_ok,
                youtube_ok,
                error_msg,
            });
        }
        self.rebuild_tray_strategies();
    }

    fn rebuild_tray_strategies(&mut self) {
        while let Some(item) = self.tray_strategy_submenu.remove_at(0) {
            drop(item);
        }
        self.tray_strategy_items.clear();

        let mut ranked: Vec<StrategyResult> = self.strategies.clone();
        ranked.sort_by(|a, b| {
            b.passed.cmp(&a.passed).then_with(|| {
                let pa = a.avg_ping_ms.unwrap_or(999_999.0);
                let pb = b.avg_ping_ms.unwrap_or(999_999.0);
                pa.partial_cmp(&pb).unwrap_or(std::cmp::Ordering::Equal)
            })
        });

        for item in ranked.into_iter().take(5) {
            let mark = if self.active_strategy == item.name {
                "✓ "
            } else {
                ""
            };
            let label = match item.avg_ping_ms {
                Some(ms) if item.passed > 0 => format!("{mark}{} ({ms:.0} ms)", item.name),
                _ => format!("{mark}{}", item.name),
            };
            let menu_item = MenuItem::new(label, true, None);
            let id = menu_item.id().clone();
            if self.tray_strategy_submenu.append(&menu_item).is_ok() {
                self.tray_strategy_items.push((id, item.name));
            }
        }
    }

    fn start_conflict_check(&mut self) {
        if self.conflicts_rx.is_some() {
            return;
        }
        let (tx, rx) = channel();
        self.conflicts_rx = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(detect_conflicts());
        });
    }

    fn refresh_process_state(&mut self) {
        let now_running = is_winws_running();
        if now_running != self.running {
            self.running = now_running;
            self.tray_toggle_item.set_text(if self.running {
                "Выключить Запрет"
            } else {
                "Включить Запрет"
            });
            if let Some(ref tray) = self.tray_icon {
                let _ = tray.set_icon(Some(make_tray_rgba(self.running)));
            }
        }
    }

    fn refresh_dir_settings(&mut self) {
        if let Some(dir) = self.zapret_dir.clone() {
            if !self.config.unlock_all_sites_applied {
                if let Ok(changed) = ensure_all_blocked_sites_enabled(&dir) {
                    self.config.unlock_all_sites_applied = true;
                    self.config.save();
                    if changed {
                        self.log("🌐 Включён обход всех заблокированных сайтов (IPSet Any + доп. список)".to_string());
                    }
                }
            }
        }
        self.reload_strategies();
        let (gf, tcp, udp) = self
            .zapret_dir
            .as_deref()
            .map(get_game_filter)
            .unwrap_or((GameFilterMode::Disabled, "1024-65535".into(), "1024-65535".into()));
        self.game_filter = gf;
        self.gf_tcp = tcp;
        self.gf_udp = udp;
        self.ipset_mode = self
            .zapret_dir
            .as_deref()
            .map(get_ipset_mode)
            .unwrap_or(IpsetMode::Loaded);
        self.user_domains = self
            .zapret_dir
            .as_deref()
            .map(list_user_domains)
            .unwrap_or_default();
    }

    fn toggle_zapret(&mut self) {
        if self.is_scanning {
            return;
        }
        if self.running {
            match stop_zapret() {
                Ok(msg) => self.log(msg),
                Err(err) => self.log(format!("❌ {err}")),
            }
        } else {
            let strat = self.active_strategy.clone();
            self.apply_strategy(&strat);
        }
        self.refresh_process_state();
    }

    fn apply_strategy(&mut self, name: &str) {
        let Some(ref dir) = self.zapret_dir else {
            self.log("❌ Папка zapret не выбрана");
            return;
        };
        match start_zapret(dir, name) {
            Ok((_child, chosen)) => {
                self.active_strategy = chosen.clone();
                self.config.last_strategy = chosen.clone();
                self.config.save();
                self.rebuild_tray_strategies();
                self.log(format!("✅ Запущена стратегия: {chosen}"));
            }
            Err(err) => {
                self.log(format!("❌ {err}"));
            }
        }
        self.refresh_process_state();
    }

    fn apply_rust_preset(&mut self) {
        let Some(dir) = self.zapret_dir.clone() else {
            self.log("❌ Папка zapret не найдена");
            return;
        };
        match apply_rust_game_fix(&dir) {
            Ok(added) => {
                self.game_filter = GameFilterMode::All;
                self.ipset_mode = get_ipset_mode(&dir);
                self.user_domains = list_user_domains(&dir);
                self.log(format!(
                    "🎮 Фикс для Rust применён: Game Filter (TCP+UDP), IPSet Any, добавлено доменов: {added}"
                ));
                if self.running {
                    let s = self.active_strategy.clone();
                    self.apply_strategy(&s);
                }
            }
            Err(err) => self.log(format!("❌ Ошибка фикса Rust: {err}")),
        }
    }

    fn start_scan(&mut self) {
        if self.is_scanning {
            return;
        }
        let Some(dir) = self.zapret_dir.clone() else {
            self.log("❌ Папка zapret не найдена");
            return;
        };
        self.reload_strategies();
        if self.strategies.is_empty() {
            self.log("❌ В папке zapret не найдены файлы general*.bat");
            return;
        }

        self.is_scanning = true;
        self.running_before_scan = self.running;
        self.strategy_before_scan = self.active_strategy.clone();
        self.scan_progress = (0, self.strategies.len());
        self.scan_current_name.clear();
        self.scan_cancel.store(false, Ordering::Relaxed);
        let cancel = self.scan_cancel.clone();
        let (tx, rx) = channel();
        self.scan_rx = Some(rx);
        self.switch_tab(Tab::Strategies);
        self.log(format!(
            "⚡ Запущен скан {} стратегий на самый быстрый путь...",
            self.strategies.len()
        ));

        std::thread::spawn(move || {
            scan_all_strategies(&dir, &tx, &cancel);
        });
    }

    fn stop_scan(&mut self) {
        self.scan_cancel.store(true, Ordering::Relaxed);
        self.log("⏹ Остановка сканирования...");
    }

    fn start_quick_ping(&mut self) {
        if self.is_pinging || self.is_scanning {
            return;
        }
        self.is_pinging = true;
        let targets = load_quick_check_targets();
        let (tx, rx) = channel();
        self.ping_rx = Some(rx);
        std::thread::spawn(move || {
            let res = benchmark_detailed(&targets);
            let _ = tx.send(res);
        });
    }

    fn start_download_zapret(&mut self) {
        if self.is_downloading || self.is_scanning {
            return;
        }
        self.is_downloading = true;
        let (tx, rx) = channel();
        self.download_rx = Some(rx);
        self.log("⬇ Скачиваю последний релиз zapret-discord-youtube с GitHub...");
        std::thread::spawn(move || {
            let res = download_latest_zapret();
            let _ = tx.send(res);
        });
    }

    fn start_check_app_update(&mut self, silent: bool) {
        if self.is_checking_update || self.is_updating_app {
            return;
        }
        self.is_checking_update = true;
        self.update_check_silent = silent;
        self.last_update_check = Instant::now();
        if !silent {
            self.update_status_text = "Проверка обновлений на GitHub...".to_string();
            self.log("🔎 Проверка обновлений Zapret Control на GitHub...");
        }
        let known_tag = self.available_update.as_ref().map(|u| u.tag.clone());
        let (tx, rx) = channel();
        self.update_check_rx = Some(rx);
        std::thread::spawn(move || {
            let res = check_app_update_fast(known_tag.as_deref());
            let _ = tx.send(res);
        });
    }

    fn start_apply_app_update(&mut self) {
        if self.is_updating_app || self.is_scanning {
            return;
        }
        let Some(info) = self.available_update.clone() else {
            return;
        };
        self.is_updating_app = true;
        self.app_update_progress = Some((0, None));
        self.app_update_error = None;
        self.update_status_text = format!("Скачивание {}...", info.tag);
        self.log(format!("⬇ Скачиваю обновление {} с GitHub...", info.tag));
        let (tx, rx) = channel();
        self.app_update_rx = Some(rx);
        std::thread::spawn(move || {
            let res = download_and_apply_app_update_with_progress(&info, &tx);
            let _ = tx.send(AppUpdateEvent::Finished(res));
        });
    }

    fn poll_background(&mut self, ctx: &egui::Context) {
        let scan_events: Vec<ScanEvent> = self
            .scan_rx
            .as_ref()
            .map(|rx| rx.try_iter().collect())
            .unwrap_or_default();
        for ev in scan_events {
            match ev {
                ScanEvent::Progress {
                    current,
                    total,
                    result,
                } => {
                    self.scan_progress = (current, total);
                    self.scan_current_name = result.name.clone();
                    if result.status == StrategyStatus::Error && !result.error_msg.is_empty() {
                        self.log(format!("❌ {}: {}", result.name, result.error_msg));
                    }
                    if let Some(slot) = self.strategies.iter_mut().find(|s| s.name == result.name) {
                        *slot = result;
                    }
                    ctx.request_repaint();
                }
                ScanEvent::Finished {
                    results: sorted,
                    cancelled,
                } => {
                    self.is_scanning = false;
                    self.scan_rx = None;
                    let mut merged = sorted.clone();
                    for existing in &self.strategies {
                        if !merged.iter().any(|r| r.name == existing.name) {
                            merged.push(existing.clone());
                        }
                    }
                    self.strategies = merged;

                    for r in &sorted {
                        let st = match r.status {
                            StrategyStatus::Ok => "ok",
                            StrategyStatus::Partial => "partial",
                            StrategyStatus::Failed => "failed",
                            StrategyStatus::Error => "error",
                            _ => "pending",
                        };
                        self.config.scan_results.insert(
                            r.name.clone(),
                            CachedScanResult {
                                status: st.to_string(),
                                passed: r.passed,
                                total: r.total,
                                avg_ping_ms: r.avg_ping_ms,
                                discord_ok: r.discord_ok,
                                youtube_ok: r.youtube_ok,
                                error_msg: r.error_msg.clone(),
                            },
                        );
                    }
                    self.config.save();
                    self.rebuild_tray_strategies();

                    if cancelled {
                        self.log("⏹ Сканирование отменено.");
                        if self.running_before_scan {
                            let prev = self.strategy_before_scan.clone();
                            self.apply_strategy(&prev);
                        } else {
                            let _ = stop_zapret();
                        }
                    } else if let Some(best) = sorted.iter().find(|r| r.passed > 0) {
                        let ping_txt = best
                            .avg_ping_ms
                            .map(|m| format!("{m:.0} ms"))
                            .unwrap_or_else(|| "—".into());
                        self.log(format!(
                            "🏆 Лучшая стратегия: {} ({}/{}, {})",
                            best.name, best.passed, best.total, ping_txt
                        ));
                        let best_name = best.name.clone();
                        self.apply_strategy(&best_name);
                    } else {
                        let _ = stop_zapret();
                        self.log("⚠ Ни одна стратегия не прошла проверку.");
                    }
                    self.refresh_process_state();
                    ctx.request_repaint();
                    break;
                }
            }
        }

        if let Some(ref rx) = self.ping_rx {
            match rx.try_recv() {
                Ok(details) => {
                    self.is_pinging = false;
                    self.ping_rx = None;
                    let total = details.len();
                    let vals: Vec<f64> = details.iter().filter_map(|(_, ms)| *ms).collect();
                    let passed = vals.len();
                    let ping_str = if passed > 0 {
                        let avg = vals.iter().sum::<f64>() / passed as f64;
                        format!("{avg:.0} ms")
                    } else {
                        "нет ответа".into()
                    };
                    self.last_ping_summary = format!("{passed}/{total} серверов • {ping_str}");
                    self.last_ping_details = details.clone();
                    self.ping_anim_start = Some(Instant::now());
                    self.last_interaction = Instant::now();
                    let breakdown: Vec<String> = details
                        .iter()
                        .map(|(name, ms)| match ms {
                            Some(v) => format!("{name}: {v:.0}ms"),
                            None => format!("{name}: ✗"),
                        })
                        .collect();
                    self.log(format!(
                        "Пинг ({}): {}",
                        self.last_ping_summary,
                        breakdown.join(", ")
                    ));
                    ctx.request_repaint();
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.is_pinging = false;
                    self.ping_rx = None;
                    self.log("❌ Ошибка потока проверки серверов");
                    ctx.request_repaint();
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }

        if let Some(ref rx) = self.domain_test_rx {
            match rx.try_recv() {
                Ok(Ok((domain, ms))) => {
                    self.is_testing_domain = false;
                    self.domain_test_rx = None;
                    let msg = format!("✓ {domain} доступен ({ms:.0} ms)");
                    self.domain_test_status = Some((true, msg.clone()));
                    self.log(msg);
                    ctx.request_repaint();
                }
                Ok(Err(err)) => {
                    self.is_testing_domain = false;
                    self.domain_test_rx = None;
                    let msg = format!("✗ {err}");
                    self.domain_test_status = Some((false, msg.clone()));
                    self.log(msg);
                    ctx.request_repaint();
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.is_testing_domain = false;
                    self.domain_test_rx = None;
                    ctx.request_repaint();
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }

        if let Some(ref rx) = self.download_rx {
            match rx.try_recv() {
                Ok(Ok(dir)) => {
                    self.is_downloading = false;
                    self.download_rx = None;
                    self.config.zapret_dir = dir.display().to_string();
                    self.config.save();
                    self.zapret_dir = Some(dir.clone());
                    let _ = ensure_all_blocked_sites_enabled(&dir);
                    self.config.unlock_all_sites_applied = true;
                    self.config.save();
                    self.refresh_dir_settings();
                    self.log(format!("✅ Zapret 2 скачан и распакован: {}", dir.display()));
                    if self.config.auto_start_zapret || !self.running {
                        if self.config.auto_start_zapret {
                            let strat = self.active_strategy.clone();
                            self.apply_strategy(&strat);
                        }
                    }
                    ctx.request_repaint();
                }
                Ok(Err(err)) => {
                    self.is_downloading = false;
                    self.download_rx = None;
                    self.log(format!("❌ {err}"));
                    ctx.request_repaint();
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.is_downloading = false;
                    self.download_rx = None;
                    ctx.request_repaint();
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }

        if let Some(ref rx) = self.update_check_rx {
            match rx.try_recv() {
                Ok(Ok(UpdateCheckOutcome::Found(info))) => {
                    self.is_checking_update = false;
                    self.update_check_rx = None;
                    self.last_update_check = Instant::now();
                    self.update_status_text = format!(
                        "Доступна новая версия {} (установлена v{DISPLAY_VERSION})",
                        info.tag
                    );
                    self.log(format!(
                        "🎉 Вышло обновление Zapret Control: {} (установлена v{DISPLAY_VERSION})",
                        info.tag
                    ));
                    self.available_update = Some(info);
                    self.last_interaction = Instant::now();
                    ctx.request_repaint();
                }
                Ok(Ok(UpdateCheckOutcome::AlreadyNotified)) => {
                    self.is_checking_update = false;
                    self.update_check_rx = None;
                    self.last_update_check = Instant::now();
                }
                Ok(Ok(UpdateCheckOutcome::UpToDate)) => {
                    self.is_checking_update = false;
                    self.update_check_rx = None;
                    self.last_update_check = Instant::now();
                    self.available_update = None;
                    self.update_status_text = format!(
                        "Установлена последняя версия (v{DISPLAY_VERSION}) • автопроверка каждые 10 сек"
                    );
                    ctx.request_repaint();
                }
                Ok(Err(err)) => {
                    self.is_checking_update = false;
                    self.update_check_rx = None;
                    self.last_update_check = Instant::now();
                    if !self.update_check_silent {
                        self.update_status_text = format!("Ошибка проверки: {err}");
                        self.log(format!("⚠ {err}"));
                        ctx.request_repaint();
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.is_checking_update = false;
                    self.update_check_rx = None;
                    self.last_update_check = Instant::now();
                    ctx.request_repaint();
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }

        if let Some(deadline) = self.pending_restart_exit_at {
            if Instant::now() >= deadline {
                self.tray_icon = None;
                std::process::exit(0);
            }
            ctx.request_repaint();
        }

        if !self.is_checking_update
            && !self.is_updating_app
            && self.pending_restart_exit_at.is_none()
            && self.last_update_check.elapsed() >= Duration::from_secs(10)
        {
            self.start_check_app_update(true);
        }

        if let Some(rx) = self.app_update_rx.take() {
            let mut keep_rx = true;
            let mut got_event = false;
            loop {
                match rx.try_recv() {
                    Ok(AppUpdateEvent::Progress { downloaded, total }) => {
                        got_event = true;
                        self.app_update_progress = Some((downloaded, total));
                        let dl_mb = downloaded as f64 / (1024.0 * 1024.0);
                        self.update_status_text = match total.filter(|&t| t > 0) {
                            Some(t) => {
                                let tot_mb = t as f64 / (1024.0 * 1024.0);
                                let pct = ((downloaded as f64 / t as f64) * 100.0).clamp(0.0, 100.0);
                                format!("Загрузка: {dl_mb:.1} / {tot_mb:.1} МБ ({pct:.0}%)")
                            }
                            None => format!("Загрузка: {dl_mb:.1} МБ"),
                        };
                    }
                    Ok(AppUpdateEvent::Finished(Ok(_path))) => {
                        got_event = true;
                        keep_rx = false;
                        self.is_updating_app = false;
                        self.app_update_progress = None;
                        self.app_update_error = None;
                        self.update_status_text = "Перезапуск...".to_string();
                        self.log("✅ Обновление установлено, перезапуск...");
                        self.tray_icon = None;
                        self.allow_exit = true;
                        self.pending_restart_exit_at =
                            Some(Instant::now() + Duration::from_millis(250));
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        break;
                    }
                    Ok(AppUpdateEvent::Finished(Err(err))) => {
                        got_event = true;
                        keep_rx = false;
                        self.is_updating_app = false;
                        self.app_update_progress = None;
                        self.app_update_error = Some(err.clone());
                        self.update_status_text = format!("Ошибка обновления: {err}");
                        self.log(format!("❌ {err}"));
                        break;
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        keep_rx = false;
                        if self.is_updating_app {
                            got_event = true;
                            self.is_updating_app = false;
                            self.app_update_progress = None;
                            let err = "Поток обновления завершился неожиданно".to_string();
                            self.app_update_error = Some(err.clone());
                            self.update_status_text = format!("Ошибка обновления: {err}");
                            self.log(format!("❌ {err}"));
                        }
                        break;
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                }
            }
            if keep_rx {
                self.app_update_rx = Some(rx);
            }
            if got_event {
                ctx.request_repaint();
            }
        }

        while let Ok(ev) = MenuEvent::receiver().try_recv() {
            if ev.id == self.tray_toggle_id {
                self.toggle_zapret();
            } else if ev.id == self.tray_scan_id {
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                self.start_scan();
            } else if ev.id == self.tray_show_id {
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            } else if ev.id == self.tray_exit_id {
                self.scan_cancel.store(true, Ordering::Relaxed);
                self.allow_exit = true;
                self.tray_icon = None;
                let _ = stop_zapret();
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else if let Some((_, strat_name)) = self
                .tray_strategy_items
                .iter()
                .find(|(id, _)| *id == ev.id)
                .cloned()
            {
                if !self.is_scanning {
                    self.apply_strategy(&strat_name);
                }
            }
        }

        // Poll conflict detector
        if let Some(ref rx) = self.conflicts_rx {
            match rx.try_recv() {
                Ok(found) => {
                    self.conflicts_rx = None;
                    for c in &found {
                        self.log(format!("⚠ Конфликт: {c}"));
                    }
                    self.conflicts = found;
                    ctx.request_repaint();
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.conflicts_rx = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }

        // Watchdog: auto-switch strategy if connection drops while running
        if let Some(ref rx) = self.watchdog_rx {
            match rx.try_recv() {
                Ok(passed) => {
                    self.watchdog_rx = None;
                    if passed == 0 && self.running && self.config.watchdog_enabled && !self.is_scanning {
                        self.watchdog_fail_streak = self.watchdog_fail_streak.saturating_add(1);
                        if self.watchdog_fail_streak >= 2 {
                            self.watchdog_fail_streak = 0;
                            let next = self
                                .strategies
                                .iter()
                                .find(|s| s.name != self.active_strategy && s.passed > 0)
                                .or_else(|| self.strategies.iter().find(|s| s.name != self.active_strategy))
                                .map(|s| s.name.clone());
                            if let Some(next_name) = next {
                                self.log(format!(
                                    "🛡 Watchdog: нет ответа на {}, переключаюсь на {next_name}",
                                    self.active_strategy
                                ));
                                self.apply_strategy(&next_name);
                            }
                        }
                    } else {
                        self.watchdog_fail_streak = 0;
                    }
                    ctx.request_repaint();
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.watchdog_rx = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }

        if self.running
            && self.config.watchdog_enabled
            && !self.is_scanning
            && !self.is_pinging
            && self.watchdog_rx.is_none()
            && self.watchdog_last_check.elapsed() >= Duration::from_secs(30)
        {
            self.watchdog_last_check = Instant::now();
            let targets = load_scan_targets(self.zapret_dir.as_deref());
            let (tx, rx) = channel();
            self.watchdog_rx = Some(rx);
            std::thread::spawn(move || {
                let (passed, _, _, _, _) = benchmark_with_groups(&targets);
                let _ = tx.send(passed);
            });
        }

        while let Ok(ev) = TrayIconEvent::receiver().try_recv() {
            if let TrayIconEvent::DoubleClick {
                button: MouseButton::Left,
                ..
            } = ev
            {
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
        }

        if self.last_status_check.elapsed() >= Duration::from_millis(1200) {
            self.last_status_check = Instant::now();
            self.refresh_process_state();
        }
    }

    // ------------------------------------------------------------------
    // UI Helpers
    // ------------------------------------------------------------------
    fn card_frame() -> Frame {
        Frame::none()
            .fill(BG_CARD)
            .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
            .rounding(Rounding::same(14.0))
            .inner_margin(Margin::same(18.0))
    }

    fn draw_nav_item(
        &mut self,
        ui: &mut Ui,
        target: Tab,
        label: &str,
        count_badge: Option<usize>,
        draw_bg: bool,
    ) {
        let selected = self.tab == target;
        let width = ui.available_width();
        let height = 40.0;
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());

        let hovered = resp.hovered();
        let hover_t = ui
            .ctx()
            .animate_bool_with_time(Id::new(("nav_hover", label)), hovered, 0.14);

        let painter = ui.painter();
        if draw_bg && hover_t > 0.01 && !selected {
            painter.rect_filled(
                rect,
                10.0,
                Color32::from_rgba_unmultiplied(51, 65, 85, (75.0 * hover_t) as u8),
            );
        }

        let fg = if selected {
            TEXT_PRIMARY
        } else {
            lerp_color(TEXT_SECONDARY, Color32::from_rgb(226, 232, 240), hover_t)
        };

        let icon_rect = Rect::from_min_size(
            Pos2::new(rect.left() + 14.0 + hover_t * 2.0, rect.center().y - 9.0),
            Vec2::splat(18.0),
        );
        draw_nav_vector_icon(
            painter,
            icon_rect,
            target,
            if selected { ACCENT_INDIGO_LT } else { fg },
        );

        painter.text(
            Pos2::new(rect.left() + 42.0 + hover_t * 2.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            label,
            egui::FontId::proportional(13.5),
            fg,
        );

        if let Some(cnt) = count_badge.filter(|&n| n > 0) {
            let txt = cnt.to_string();
            let badge_rect = Rect::from_min_size(
                Pos2::new(rect.right() - 36.0, rect.center().y - 9.5),
                Vec2::new(26.0, 19.0),
            );
            painter.rect_filled(
                badge_rect,
                9.5,
                if selected {
                    Color32::from_rgba_unmultiplied(129, 140, 248, 50)
                } else {
                    BG_CARD_ALT
                },
            );
            painter.text(
                badge_rect.center(),
                egui::Align2::CENTER_CENTER,
                txt,
                egui::FontId::proportional(11.0),
                if selected { TEXT_PRIMARY } else { TEXT_MUTED },
            );
        }

        if resp.clicked() {
            self.switch_tab(target);
        }
    }

    fn draw_sidebar(&mut self, ui: &mut Ui) {
        ui.vertical(|ui| {
            ui.set_width(ui.available_width());
            ui.add_space(4.0);

            // Brand header with actual shield logo
            ui.horizontal(|ui| {
                if let Some(ref tex) = self.logo_tex {
                    ui.add(egui::Image::new((tex.id(), Vec2::splat(38.0))));
                }
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.label(RichText::new("ZAPRET").size(18.5).strong().color(TEXT_PRIMARY));
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Control")
                                .size(12.0)
                                .color(ACCENT_INDIGO_LT),
                        );
                        ui.label(
                            RichText::new(format!("v{DISPLAY_VERSION}"))
                                .size(11.0)
                                .color(TEXT_MUTED),
                        );
                    });
                    let tg = ui.add(
                        egui::Label::new(
                            RichText::new("by @L0kme")
                                .size(10.5)
                                .color(TEXT_MUTED),
                        )
                        .sense(Sense::click()),
                    );
                    if tg.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if tg.on_hover_text("Telegram: @L0kme").clicked() {
                        ui.ctx().open_url(egui::OpenUrl::new_tab("https://t.me/L0kme"));
                    }
                });
            });

            ui.add_space(12.0);

            // Animated radar status card in sidebar
            let time = ui.ctx().input(|i| i.time as f32);
            let active_t = ui
                .ctx()
                .animate_bool_with_time(Id::new("sb_active"), self.running, 0.30);
            let (status_col, bg_tint, status_txt) = if self.is_scanning {
                (
                    ACCENT_INDIGO_LT,
                    Color32::from_rgba_unmultiplied(99, 102, 241, 26),
                    "СКАНИРОВАНИЕ",
                )
            } else {
                let c = lerp_color(ACCENT_ROSE, ACCENT_EMERALD_LT, active_t);
                let bg = lerp_color(
                    Color32::from_rgba_unmultiplied(239, 68, 68, 18),
                    Color32::from_rgba_unmultiplied(16, 185, 129, 26),
                    active_t,
                );
                let lbl = if self.running { "ОБХОД АКТИВЕН" } else { "ОТКЛЮЧЁН" };
                (c, bg, lbl)
            };

            Frame::none()
                .fill(bg_tint)
                .stroke(Stroke::new(
                    1.0_f32,
                    Color32::from_rgba_unmultiplied(status_col.r(), status_col.g(), status_col.b(), 115),
                ))
                .rounding(Rounding::same(10.0))
                .inner_margin(Margin::symmetric(12.0, 9.0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let (dot_rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                        let p = ui.painter();
                        if self.is_scanning {
                            draw_spinner(p, dot_rect.center(), 6.0, time, ACCENT_INDIGO_LT);
                        } else if self.running {
                            // Double sonar ripple
                            for phase_off in [0.0_f32, 0.5_f32] {
                                let wave = (time * 0.9 + phase_off).fract();
                                let r = 4.0 + wave * 6.5;
                                let alpha = ((1.0 - wave) * 110.0) as u8;
                                p.circle_stroke(
                                    dot_rect.center(),
                                    r,
                                    Stroke::new(
                                        1.2_f32,
                                        Color32::from_rgba_unmultiplied(
                                            status_col.r(),
                                            status_col.g(),
                                            status_col.b(),
                                            alpha,
                                        ),
                                    ),
                                );
                            }
                            p.circle_filled(dot_rect.center(), 4.0, status_col);
                        } else {
                            p.circle_filled(dot_rect.center(), 4.0, status_col);
                        }
                        ui.label(RichText::new(status_txt).color(status_col).strong().size(12.0));
                    });
                    if self.running || self.is_scanning {
                        ui.add_space(2.0);
                        let sub = if self.is_scanning && !self.scan_current_name.is_empty() {
                            self.scan_current_name.as_str()
                        } else {
                            self.active_strategy.as_str()
                        };
                        ui.label(
                            RichText::new(sub)
                                .size(11.0)
                                .color(TEXT_SECONDARY),
                        );
                    }
                });

            ui.add_space(16.0);
            ui.label(RichText::new("МЕНЮ").size(10.5).strong().color(TEXT_MUTED));
            ui.add_space(2.0);

            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                let nav_top = ui.cursor().min;
                let nav_w = ui.available_width();
                let active_idx = match self.tab {
                    Tab::Dashboard => 0,
                    Tab::Strategies => 1,
                    Tab::Settings => 2,
                    Tab::Logs => 3,
                };
                let target_y = nav_top.y + (active_idx as f32) * 46.0;
                let glider_y = ui
                    .ctx()
                    .animate_value_with_time(Id::new("nav_glider_y"), target_y, 0.20);
                let glider_rect = Rect::from_min_size(
                    Pos2::new(nav_top.x, glider_y),
                    Vec2::new(nav_w, 40.0),
                );
                let p = ui.painter();
                p.rect(
                    glider_rect,
                    10.0,
                    Color32::from_rgba_unmultiplied(99, 102, 241, 36),
                    Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(129, 140, 248, 125)),
                );
                let bar = Rect::from_min_size(
                    Pos2::new(glider_rect.left() + 3.0, glider_rect.top() + 8.0),
                    Vec2::new(3.0, glider_rect.height() - 16.0),
                );
                p.rect_filled(bar, 2.0, ACCENT_INDIGO_LT);

                self.draw_nav_item(ui, Tab::Dashboard, "Главная", None, true);
                self.draw_nav_item(ui, Tab::Strategies, "Стратегии и скан", Some(self.strategies.len()), true);
                self.draw_nav_item(ui, Tab::Settings, "Настройки", None, true);
                self.draw_nav_item(ui, Tab::Logs, "Журнал событий", Some(self.logs.len()), true);
            });

            let mut trigger_check = false;
            let mut trigger_update = false;
            let avail_tag = self.available_update.as_ref().map(|u| u.tag.clone());
            ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
                ui.add_space(2.0);
                if let Some(tag) = avail_tag {
                    let btn_label = if self.is_updating_app {
                        match self.app_update_progress {
                            Some((dl, Some(tot))) if tot > 0 => {
                                let pct = ((dl as f64 / tot as f64) * 100.0).clamp(0.0, 100.0);
                                format!("Загрузка {pct:.0}%...")
                            }
                            Some((dl, None)) if dl > 0 => {
                                format!("Загрузка {:.1} МБ...", dl as f64 / (1024.0 * 1024.0))
                            }
                            _ => "Установка...".to_string(),
                        }
                    } else {
                        format!("Обновить до {tag}")
                    };
                    let upd_btn = egui::Button::new(
                        RichText::new(btn_label)
                            .strong()
                            .size(12.5)
                            .color(ACCENT_EMERALD_DARK),
                    )
                    .fill(ACCENT_EMERALD_LT)
                    .rounding(Rounding::same(10.0))
                    .min_size(Vec2::new(ui.available_width(), 36.0));
                    if ui
                        .add_enabled(!self.is_updating_app && !self.is_scanning, upd_btn)
                        .clicked()
                    {
                        trigger_update = true;
                    }
                } else {
                    let manual_check = self.is_checking_update && !self.update_check_silent;
                    let chk_btn = egui::Button::new(
                        RichText::new(if manual_check {
                            "Проверка обновлений..."
                        } else {
                            "Проверить обновления"
                        })
                        .size(12.0)
                        .color(TEXT_SECONDARY),
                    )
                    .fill(BG_CARD_ALT)
                    .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                    .rounding(Rounding::same(10.0))
                    .min_size(Vec2::new(ui.available_width(), 32.0));
                    if ui
                        .add_enabled(!manual_check && !self.is_updating_app, chk_btn)
                        .clicked()
                    {
                        trigger_check = true;
                    }
                }
            });
            if trigger_update {
                self.start_apply_app_update();
            } else if trigger_check {
                self.start_check_app_update(false);
            }
        });
    }

    fn draw_power_button(&self, ui: &mut Ui) -> egui::Response {
        let size = Vec2::new(196.0, 54.0);
        let enabled = !self.is_scanning;
        let sense = if enabled { Sense::click() } else { Sense::hover() };
        let (rect, resp) = ui.allocate_exact_size(size, sense);

        let ctx = ui.ctx();
        let time = ctx.input(|i| i.time as f32);
        let active_t = ctx.animate_bool_with_time(Id::new("pwr_on"), self.running, 0.30);
        let hovered = resp.hovered() && enabled;
        let hover_t = ctx.animate_bool_with_time(Id::new("pwr_hover"), hovered, 0.15);
        let press_t = ctx.animate_bool_with_time(Id::new("pwr_press"), resp.is_pointer_button_down_on(), 0.08);

        let base_fill = lerp_color(ACCENT_EMERALD, ACCENT_ROSE, active_t);
        let hover_fill = lerp_color(ACCENT_EMERALD_LT, Color32::from_rgb(248, 86, 86), active_t);
        let fill = lerp_color(base_fill, hover_fill, hover_t);
        let stroke_col = lerp_color(
            Color32::from_rgb(110, 231, 183),
            Color32::from_rgb(254, 148, 148),
            active_t,
        );
        let text_col = lerp_color(ACCENT_EMERALD_DARK, Color32::WHITE, active_t);
        let label = if self.running {
            "ВЫКЛЮЧИТЬ ЗАПРЕТ"
        } else {
            "ВКЛЮЧИТЬ ЗАПРЕТ"
        };

        let draw_rect = rect.shrink(press_t * 1.5);
        let p = ui.painter();
        let breath = (time * 2.4).sin() * 0.5 + 0.5;
        let glow_alpha = (hover_t * 42.0 + active_t * (22.0 + breath * 22.0)) as u8;
        if glow_alpha > 0 {
            let glow_rect = draw_rect.expand(2.5 + hover_t * 2.0 + active_t * breath * 1.8);
            p.rect_filled(
                glow_rect,
                16.0,
                Color32::from_rgba_unmultiplied(fill.r(), fill.g(), fill.b(), glow_alpha),
            );
        }
        p.rect(
            draw_rect,
            13.0,
            if enabled {
                fill
            } else {
                Color32::from_rgb(45, 55, 72)
            },
            Stroke::new(1.0_f32, stroke_col),
        );

        let glyph_center = Pos2::new(draw_rect.left() + 26.0, draw_rect.center().y);
        draw_power_glyph(p, glyph_center, 8.0, text_col);
        p.text(
            Pos2::new(draw_rect.left() + 45.0, draw_rect.center().y),
            egui::Align2::LEFT_CENTER,
            label,
            egui::FontId::proportional(13.5),
            text_col,
        );

        resp
    }

    fn draw_dashboard(&mut self, ui: &mut Ui) {
        egui::ScrollArea::vertical()
            .id_salt("dashboard_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                self.draw_dashboard_content(ui);
            });
    }

    fn draw_dashboard_content(&mut self, ui: &mut Ui) {
        let time = ui.ctx().input(|i| i.time as f32);
        if let Some(info) = self.available_update.clone() {
            let mut do_update = false;
            let has_err = self.app_update_error.is_some();
            Frame::none()
                .fill(if has_err {
                    Color32::from_rgb(42, 18, 26)
                } else {
                    Color32::from_rgb(13, 39, 34)
                })
                .stroke(Stroke::new(
                    1.0_f32,
                    if has_err { ACCENT_ROSE } else { ACCENT_EMERALD },
                ))
                .rounding(Rounding::same(13.0))
                .inner_margin(Margin::symmetric(16.0, 12.0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let left_w = (ui.available_width() - 172.0).max(200.0);
                        ui.vertical(|ui| {
                            ui.set_max_width(left_w);
                            ui.label(
                                RichText::new(format!(
                                    "Доступно обновление Zapret Control {} (текущая v{DISPLAY_VERSION})",
                                    info.tag
                                ))
                                .strong()
                                .size(14.0)
                                .color(Color32::from_rgb(167, 243, 208)),
                            );
                            if !info.notes.is_empty() {
                                let preview = info
                                    .notes
                                    .lines()
                                    .find(|l| !l.trim().is_empty())
                                    .unwrap_or("")
                                    .trim()
                                    .trim_start_matches(['#', '-', '*', ' ']);
                                if !preview.is_empty() {
                                    ui.label(
                                        RichText::new(preview)
                                            .size(12.0)
                                            .color(Color32::from_rgb(209, 250, 229)),
                                    );
                                }
                            }
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let btn_text = if self.is_updating_app {
                                match self.app_update_progress {
                                    Some((dl, Some(tot))) if tot > 0 => {
                                        let pct = ((dl as f64 / tot as f64) * 100.0).clamp(0.0, 100.0);
                                        format!("Загрузка {pct:.0}%...")
                                    }
                                    Some((dl, None)) if dl > 0 => {
                                        format!("Загрузка {:.1} МБ...", dl as f64 / (1024.0 * 1024.0))
                                    }
                                    _ => "Установка...".to_string(),
                                }
                            } else if has_err {
                                "Повторить".to_string()
                            } else {
                                "Обновить сейчас".to_string()
                            };
                            let upd_btn = egui::Button::new(
                                RichText::new(btn_text)
                                    .strong()
                                    .color(ACCENT_EMERALD_DARK),
                            )
                            .fill(ACCENT_EMERALD_LT)
                            .rounding(Rounding::same(10.0))
                            .min_size(Vec2::new(154.0, 34.0));
                            if ui
                                .add_enabled(!self.is_updating_app && !self.is_scanning, upd_btn)
                                .clicked()
                            {
                                do_update = true;
                            }
                        });
                    });

                    if self.is_updating_app {
                        ui.add_space(8.0);
                        let (frac_opt, status_txt) = match self.app_update_progress {
                            Some((dl, Some(tot))) if tot > 0 => {
                                let f = (dl as f32 / tot as f32).clamp(0.0, 1.0);
                                let dl_mb = dl as f64 / (1024.0 * 1024.0);
                                let tot_mb = tot as f64 / (1024.0 * 1024.0);
                                (
                                    Some(f),
                                    format!("{dl_mb:.1} / {tot_mb:.1} МБ ({:.0}%)", f * 100.0),
                                )
                            }
                            Some((dl, _)) if dl > 0 => {
                                let dl_mb = dl as f64 / (1024.0 * 1024.0);
                                (None, format!("Загружено {dl_mb:.1} МБ..."))
                            }
                            _ => (None, "Подключение к GitHub...".to_string()),
                        };
                        ui.horizontal(|ui| {
                            let bar_w = (ui.available_width() - 175.0).max(160.0);
                            let bar_rect = ui.allocate_space(Vec2::new(bar_w, 6.0)).1;
                            let p = ui.painter();
                            p.rect_filled(bar_rect, 3.0, BG_TRACK);
                            if let Some(frac) = frac_opt {
                                if frac > 0.0 {
                                    let fill_rect = Rect::from_min_size(
                                        bar_rect.min,
                                        Vec2::new(bar_rect.width() * frac, bar_rect.height()),
                                    );
                                    p.rect_filled(fill_rect, 3.0, ACCENT_EMERALD_LT);
                                }
                            } else {
                                let sweep = (time * 1.1).fract();
                                let w = bar_rect.width() * 0.30;
                                let sx = bar_rect.left() - w + (bar_rect.width() + w) * sweep;
                                let pill = Rect::from_min_size(
                                    Pos2::new(sx, bar_rect.top()),
                                    Vec2::new(w, bar_rect.height()),
                                )
                                .intersect(bar_rect);
                                p.rect_filled(pill, 3.0, ACCENT_EMERALD_LT);
                            }
                            ui.add_space(10.0);
                            ui.label(
                                RichText::new(status_txt)
                                    .size(12.0)
                                    .color(Color32::from_rgb(209, 250, 229)),
                            );
                        });
                    } else if let Some(ref err) = self.app_update_error {
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(format!("❌ Ошибка обновления: {err}"))
                                .size(12.0)
                                .color(ACCENT_ROSE),
                        );
                    }
                });
            ui.add_space(10.0);
            if do_update {
                self.start_apply_app_update();
            }
        }

        if self.is_downloading {
            Frame::none()
                .fill(Color32::from_rgba_unmultiplied(99, 102, 241, 22))
                .stroke(Stroke::new(1.0_f32, ACCENT_INDIGO))
                .rounding(Rounding::same(12.0))
                .inner_margin(Margin::symmetric(16.0, 10.0))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new("Идёт скачивание zapret-discord-youtube с GitHub...")
                            .strong()
                            .color(ACCENT_INDIGO_LT),
                    );
                });
            ui.add_space(10.0);
        }

        if !self.conflicts.is_empty() {
            let mut recheck = false;
            Frame::none()
                .fill(Color32::from_rgba_unmultiplied(245, 158, 11, 20))
                .stroke(Stroke::new(1.0_f32, ACCENT_AMBER))
                .rounding(Rounding::same(12.0))
                .inner_margin(Margin::symmetric(16.0, 10.0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new("⚠ Обнаружены возможные конфликты:")
                                    .strong()
                                    .color(ACCENT_AMBER),
                            );
                            for c in &self.conflicts {
                                ui.label(RichText::new(format!("• {c}")).size(12.0).color(TEXT_PRIMARY));
                            }
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.button("Перепроверить").clicked() {
                                recheck = true;
                            }
                        });
                    });
                });
            ui.add_space(10.0);
            if recheck {
                self.start_conflict_check();
            }
        }

        // Animated Hero Control Card
        let hero_t = ui
            .ctx()
            .animate_bool_with_time(Id::new("hero_card_active"), self.running, 0.34);
        let hero_stroke_col = lerp_color(
            BORDER_SUBTLE,
            Color32::from_rgba_unmultiplied(16, 185, 129, 145),
            hero_t,
        );
        let hero_fill = lerp_color(BG_CARD, Color32::from_rgb(14, 27, 37), hero_t);

        Frame::none()
            .fill(hero_fill)
            .stroke(Stroke::new(1.0_f32 + 0.3 * hero_t, hero_stroke_col))
            .rounding(Rounding::same(15.0))
            .inner_margin(Margin::same(20.0))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            if self.running {
                                badge_pill(
                                    ui,
                                    "ЗАЩИТА ВКЛЮЧЕНА",
                                    ACCENT_EMERALD_LT,
                                    Color32::from_rgba_unmultiplied(16, 185, 129, 30),
                                    ACCENT_EMERALD,
                                );
                            } else {
                                badge_pill(
                                    ui,
                                    "ВЫКЛЮЧЕНО",
                                    TEXT_SECONDARY,
                                    BG_CARD_ALT,
                                    BORDER_SUBTLE,
                                );
                            }
                            let engine = detect_engine_label(self.zapret_dir.as_deref());
                            badge_pill(ui, engine, ACCENT_INDIGO_LT, BG_CARD_ALT, BORDER_SUBTLE);
                            if hero_t > 0.02 {
                                let (wave_rect, _) = ui.allocate_exact_size(Vec2::new(72.0, 20.0), Sense::hover());
                                draw_wave_activity(ui.painter(), wave_rect, time, hero_t, ACCENT_EMERALD_LT);
                            }
                        });

                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(if self.running {
                                "Обход блокировок работает"
                            } else {
                                "Обход DPI остановлен"
                            })
                            .size(21.0)
                            .strong()
                            .color(TEXT_PRIMARY),
                        );

                        ui.add_space(8.0);

                        let mut selected_strategy: Option<String> = None;
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Стратегия:").size(13.0).color(TEXT_SECONDARY));
                            let selected_item = self
                                .strategies
                                .iter()
                                .find(|s| s.name == self.active_strategy)
                                .cloned();
                            let current_label = self.active_strategy.clone();
                            ui.add_enabled_ui(!self.is_scanning, |ui| {
                                egui::ComboBox::from_id_salt("dashboard_strategy_select")
                                    .selected_text(current_label)
                                    .width(220.0)
                                    .show_ui(ui, |ui| {
                                        for item in &self.strategies {
                                            let label = match item.avg_ping_ms {
                                                Some(ms) if item.passed > 0 => {
                                                    format!(
                                                        "{}  ({}/{}, {ms:.0} ms)",
                                                        item.name, item.passed, item.total
                                                    )
                                                }
                                                _ => item.name.clone(),
                                            };
                                            if ui
                                                .selectable_label(self.active_strategy == item.name, label)
                                                .clicked()
                                            {
                                                selected_strategy = Some(item.name.clone());
                                            }
                                        }
                                    });
                            });

                            if let Some(ref item) = selected_item {
                                if let Some(ms) = item.avg_ping_ms.filter(|_| item.passed > 0) {
                                    let col = if item.passed == item.total {
                                        ACCENT_EMERALD_LT
                                    } else {
                                        ACCENT_AMBER
                                    };
                                    badge_pill(
                                        ui,
                                        &format!("{}/{} • {ms:.0} ms", item.passed, item.total),
                                        col,
                                        BG_CARD_ALT,
                                        BORDER_SUBTLE,
                                    );
                                }
                            }
                        });

                        if let Some(chosen) = selected_strategy {
                            self.active_strategy = chosen.clone();
                            self.config.last_strategy = chosen.clone();
                            self.config.save();
                            self.log(format!("Выбрана стратегия: {chosen}"));
                            if self.running {
                                self.apply_strategy(&chosen);
                            }
                        }

                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(format!("Последняя диагностика: {}", self.last_ping_summary))
                                .size(12.0)
                                .color(TEXT_MUTED),
                        );
                    });

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if self.draw_power_button(ui).clicked() {
                            self.toggle_zapret();
                        }
                    });
                });
            });

        ui.add_space(12.0);

        // Two Action Cards
        ui.columns(2, |cols| {
            Self::card_frame().show(&mut cols[0], |ui| {
                ui.set_min_height(148.0);
                ui.label(
                    RichText::new("Умный подбор стратегии")
                        .size(15.5)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new("Проверит все конфиги general*.bat на реальный отклик Discord и YouTube и сам включит самый быстрый.")
                        .size(12.5)
                        .color(TEXT_SECONDARY),
                );
                ui.add_space(12.0);
                let scan_btn = egui::Button::new(
                    RichText::new(if self.is_scanning {
                        "Сканирование запущено..."
                    } else {
                        "Найти самую быструю стратегию"
                    })
                    .strong()
                    .color(Color32::WHITE),
                )
                .fill(ACCENT_INDIGO)
                .stroke(Stroke::new(1.0_f32, ACCENT_INDIGO_LT))
                .rounding(Rounding::same(10.0))
                .min_size(Vec2::new(ui.available_width(), 38.0));
                if ui.add_enabled(!self.is_scanning, scan_btn).clicked() {
                    self.start_scan();
                }
            });

            Self::card_frame().show(&mut cols[1], |ui| {
                ui.set_min_height(148.0);
                ui.label(
                    RichText::new("Быстрая проверка серверов")
                        .size(15.5)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.add_space(4.0);
                if self.is_pinging {
                    ui.horizontal(|ui| {
                        let (sp_rect, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
                        draw_spinner(ui.painter(), sp_rect.center(), 6.5, time, ACCENT_INDIGO_LT);
                        ui.label(
                            RichText::new("Измеряю отклик Discord, YouTube и Cloudflare...")
                                .size(12.5)
                                .color(ACCENT_INDIGO_LT),
                        );
                    });
                    ui.add_space(6.0);
                    let bar_rect = ui.allocate_space(Vec2::new(ui.available_width(), 5.0)).1;
                    let p = ui.painter();
                    p.rect_filled(bar_rect, 2.5, BG_TRACK);
                    let sweep = (time * 1.1).fract();
                    let w = bar_rect.width() * 0.34;
                    let sx = bar_rect.left() - w + (bar_rect.width() + w) * sweep;
                    let pill = Rect::from_min_size(Pos2::new(sx, bar_rect.top()), Vec2::new(w, 5.0))
                        .intersect(bar_rect);
                    p.rect_filled(pill, 2.5, ACCENT_INDIGO_LT);
                } else if self.last_ping_details.is_empty() {
                    ui.label(
                        RichText::new("Нажмите «Проверить пинг», чтобы измерить задержку до Discord, YouTube и Cloudflare на текущей стратегии.")
                            .size(12.5)
                            .color(TEXT_SECONDARY),
                    );
                } else {
                    let ping_elapsed = self
                        .ping_anim_start
                        .map(|t| t.elapsed().as_secs_f32())
                        .unwrap_or(1.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                        for (idx, (name, ms)) in self.last_ping_details.iter().enumerate() {
                            let delay = (idx as f32) * 0.045;
                            let local_t = ((ping_elapsed - delay) / 0.22).clamp(0.0, 1.0);
                            let ease = ease_out_cubic(local_t);
                            ui.scope(|ui| {
                                ui.set_opacity(ease);
                                let (txt, col, bg) = match ms {
                                    Some(v) => {
                                        let c = if *v < 220.0 {
                                            ACCENT_EMERALD_LT
                                        } else {
                                            ACCENT_AMBER
                                        };
                                        (
                                            format!("{name}: {v:.0} ms"),
                                            c,
                                            Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), 20),
                                        )
                                    }
                                    None => (
                                        format!("{name}: недоступен"),
                                        ACCENT_ROSE,
                                        Color32::from_rgba_unmultiplied(239, 68, 68, 22),
                                    ),
                                };
                                badge_pill(ui, &txt, col, bg, BORDER_SUBTLE);
                            });
                        }
                    });
                }
                ui.add_space(12.0);
                let ping_btn = egui::Button::new(
                    RichText::new(if self.is_pinging {
                        "Проверка..."
                    } else {
                        "Проверить пинг"
                    })
                    .strong()
                    .color(TEXT_PRIMARY),
                )
                .fill(BG_CARD_ALT)
                .stroke(Stroke::new(1.0_f32, BORDER_BRIGHT))
                .rounding(Rounding::same(10.0))
                .min_size(Vec2::new(ui.available_width(), 38.0));
                if ui
                    .add_enabled(!self.is_pinging && !self.is_scanning, ping_btn)
                    .clicked()
                {
                    self.start_quick_ping();
                }
            });
        });

        ui.add_space(12.0);

        // Segmented Quick Filters Card
        Self::card_frame().show(ui, |ui| {
            let mut run_rust_fix = false;
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Режимы сетевой фильтрации")
                        .size(15.5)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let rust_ready = self.game_filter == GameFilterMode::All
                        && self.ipset_mode == IpsetMode::Any
                        && self.user_domains.iter().any(|d| d == "facepunch.com");
                    let btn = egui::Button::new(
                        RichText::new(if rust_ready {
                            "🎮 Фикс для Rust (активен)"
                        } else {
                            "🎮 Включить фикс для Rust"
                        })
                        .size(12.0)
                        .strong()
                        .color(if rust_ready { ACCENT_EMERALD_LT } else { Color32::WHITE }),
                    )
                    .fill(if rust_ready {
                        Color32::from_rgba_unmultiplied(16, 185, 129, 24)
                    } else {
                        ACCENT_INDIGO
                    })
                    .stroke(Stroke::new(
                        1.0_f32,
                        if rust_ready { ACCENT_EMERALD } else { ACCENT_INDIGO },
                    ))
                    .rounding(Rounding::same(8.0));
                    if ui
                        .add(btn)
                        .on_hover_text("Включает Game Filter (TCP+UDP 1024-65535), IPSet Any и домены Facepunch/EasyAntiCheat")
                        .clicked()
                    {
                        run_rust_fix = true;
                    }
                });
            });
            if run_rust_fix {
                self.apply_rust_preset();
            }
            ui.add_space(10.0);

            // Game Filter gliding segmented control
            ui.horizontal(|ui| {
                ui.allocate_ui_with_layout(
                    Vec2::new(105.0, 32.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.label(RichText::new("Game Filter:").size(13.0).color(TEXT_SECONDARY));
                    },
                );
                Frame::none()
                    .fill(BG_TRACK)
                    .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                    .rounding(Rounding::same(10.0))
                    .inner_margin(Margin::same(3.0))
                    .show(ui, |ui| {
                        let modes = [
                            GameFilterMode::Disabled,
                            GameFilterMode::All,
                            GameFilterMode::Tcp,
                            GameFilterMode::Udp,
                        ];
                        let pad = 12.0_f32;
                        let gap = 4.0_f32;
                        let font_id = egui::FontId::proportional(12.0);
                        let widths: Vec<f32> = modes
                            .iter()
                            .map(|m| {
                                ui.fonts(|f| {
                                    f.layout_no_wrap(m.label().to_string(), font_id.clone(), TEXT_PRIMARY)
                                        .size()
                                        .x
                                }) + pad * 2.0
                            })
                            .collect();
                        let track_top = ui.cursor().min;
                        let active_idx = modes
                            .iter()
                            .position(|&m| m == self.game_filter)
                            .unwrap_or(0);
                        let target_x = track_top.x
                            + widths[..active_idx].iter().sum::<f32>()
                            + (active_idx as f32) * gap;
                        let target_w = widths[active_idx];
                        let cur_x = ui
                            .ctx()
                            .animate_value_with_time(Id::new("gf_pill_x"), target_x, 0.20);
                        let cur_w = ui
                            .ctx()
                            .animate_value_with_time(Id::new("gf_pill_w"), target_w, 0.20);
                        ui.painter().rect_filled(
                            Rect::from_min_size(Pos2::new(cur_x, track_top.y), Vec2::new(cur_w, 26.0)),
                            7.0,
                            ACCENT_INDIGO,
                        );

                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = gap;
                            for (idx, mode) in modes.into_iter().enumerate() {
                                let active = self.game_filter == mode;
                                let (r, resp) = ui.allocate_exact_size(
                                    Vec2::new(widths[idx], 26.0),
                                    Sense::click(),
                                );
                                if resp.hovered() && !active {
                                    ui.painter().rect_filled(
                                        r,
                                        7.0,
                                        Color32::from_rgba_unmultiplied(51, 65, 85, 75),
                                    );
                                }
                                let col = if active {
                                    Color32::WHITE
                                } else if resp.hovered() {
                                    TEXT_PRIMARY
                                } else {
                                    TEXT_SECONDARY
                                };
                                ui.painter().text(
                                    r.center(),
                                    egui::Align2::CENTER_CENTER,
                                    mode.label(),
                                    font_id.clone(),
                                    col,
                                );
                                if resp.clicked() && !active {
                                    self.game_filter = mode;
                                    self.last_interaction = Instant::now();
                                    if let Some(ref dir) = self.zapret_dir {
                                        set_game_filter(dir, mode, &self.gf_tcp, &self.gf_udp);
                                        self.log(format!("Game Filter: {}", mode.label()));
                                        if self.running {
                                            let s = self.active_strategy.clone();
                                            self.apply_strategy(&s);
                                        }
                                    }
                                }
                            }
                        });
                    });
            });

            ui.add_space(8.0);

            // IPSet gliding segmented control
            ui.horizontal(|ui| {
                ui.allocate_ui_with_layout(
                    Vec2::new(105.0, 32.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.label(RichText::new("IPSet фильтр:").size(13.0).color(TEXT_SECONDARY));
                    },
                );
                Frame::none()
                    .fill(BG_TRACK)
                    .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                    .rounding(Rounding::same(10.0))
                    .inner_margin(Margin::same(3.0))
                    .show(ui, |ui| {
                        let modes = [IpsetMode::Loaded, IpsetMode::None, IpsetMode::Any];
                        let pad = 12.0_f32;
                        let gap = 4.0_f32;
                        let font_id = egui::FontId::proportional(12.0);
                        let widths: Vec<f32> = modes
                            .iter()
                            .map(|m| {
                                ui.fonts(|f| {
                                    f.layout_no_wrap(m.label().to_string(), font_id.clone(), TEXT_PRIMARY)
                                        .size()
                                        .x
                                }) + pad * 2.0
                            })
                            .collect();
                        let track_top = ui.cursor().min;
                        let active_idx = modes
                            .iter()
                            .position(|&m| m == self.ipset_mode)
                            .unwrap_or(0);
                        let target_x = track_top.x
                            + widths[..active_idx].iter().sum::<f32>()
                            + (active_idx as f32) * gap;
                        let target_w = widths[active_idx];
                        let cur_x = ui
                            .ctx()
                            .animate_value_with_time(Id::new("ipset_pill_x"), target_x, 0.20);
                        let cur_w = ui
                            .ctx()
                            .animate_value_with_time(Id::new("ipset_pill_w"), target_w, 0.20);
                        ui.painter().rect_filled(
                            Rect::from_min_size(Pos2::new(cur_x, track_top.y), Vec2::new(cur_w, 26.0)),
                            7.0,
                            ACCENT_INDIGO,
                        );

                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = gap;
                            for (idx, mode) in modes.into_iter().enumerate() {
                                let active = self.ipset_mode == mode;
                                let (r, resp) = ui.allocate_exact_size(
                                    Vec2::new(widths[idx], 26.0),
                                    Sense::click(),
                                );
                                if resp.hovered() && !active {
                                    ui.painter().rect_filled(
                                        r,
                                        7.0,
                                        Color32::from_rgba_unmultiplied(51, 65, 85, 75),
                                    );
                                }
                                let col = if active {
                                    Color32::WHITE
                                } else if resp.hovered() {
                                    TEXT_PRIMARY
                                } else {
                                    TEXT_SECONDARY
                                };
                                ui.painter().text(
                                    r.center(),
                                    egui::Align2::CENTER_CENTER,
                                    mode.label(),
                                    font_id.clone(),
                                    col,
                                );
                                if resp.clicked() && !active {
                                    self.last_interaction = Instant::now();
                                    if let Some(ref dir) = self.zapret_dir {
                                        match set_ipset_mode(dir, mode) {
                                            Ok(msg) => {
                                                self.ipset_mode = mode;
                                                self.log(msg);
                                                if self.running {
                                                    let s = self.active_strategy.clone();
                                                    self.apply_strategy(&s);
                                                }
                                            }
                                            Err(err) => self.log(format!("❌ {err}")),
                                        }
                                    }
                                }
                            }
                        });
                    });
            });
        });
    }

    fn draw_strategies(&mut self, ui: &mut Ui) {
        let ok_count = self
            .strategies
            .iter()
            .filter(|s| s.status == StrategyStatus::Ok)
            .count();

        Self::card_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Стратегии обхода (general*.bat)")
                        .size(17.0)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ok_count > 0 {
                        badge_pill(
                            ui,
                            &format!("Рабочих: {ok_count}"),
                            ACCENT_EMERALD_LT,
                            Color32::from_rgba_unmultiplied(16, 185, 129, 25),
                            ACCENT_EMERALD,
                        );
                    }
                    badge_pill(
                        ui,
                        &format!("Всего: {}", self.strategies.len()),
                        TEXT_SECONDARY,
                        BG_CARD_ALT,
                        BORDER_SUBTLE,
                    );
                });
            });

            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.strategy_filter)
                        .hint_text("Поиск стратегии...")
                        .desired_width(240.0),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if self.is_scanning {
                        let stop_btn = egui::Button::new(
                            RichText::new("Остановить скан").color(Color32::WHITE).strong(),
                        )
                        .fill(ACCENT_ROSE)
                        .min_size(Vec2::new(165.0, 34.0));
                        if ui.add(stop_btn).clicked() {
                            self.stop_scan();
                        }
                    } else {
                        let scan_btn = egui::Button::new(
                            RichText::new("Скан самых быстрых путей")
                                .color(Color32::WHITE)
                                .strong(),
                        )
                        .fill(ACCENT_INDIGO)
                        .min_size(Vec2::new(205.0, 34.0));
                        if ui.add(scan_btn).clicked() {
                            self.start_scan();
                        }
                    }
                });
            });

            if self.is_scanning {
                ui.add_space(10.0);
                let (cur, tot) = self.scan_progress;
                let raw_frac = if tot > 0 { cur as f32 / tot as f32 } else { 0.0 };
                let smooth_frac = ui
                    .ctx()
                    .animate_value_with_time(Id::new("scan_prog_bar"), raw_frac, 0.18);
                ui.add(
                    egui::ProgressBar::new(smooth_frac)
                        .fill(ACCENT_INDIGO)
                        .show_percentage()
                        .text(format!("Проверка {cur}/{tot}: {}", self.scan_current_name)),
                );
            }
        });

        ui.add_space(10.0);

        let filter_q = self.strategy_filter.trim().to_ascii_lowercase();
        let time = ui.ctx().input(|i| i.time as f32);
        let mut to_apply: Option<String> = None;

        Self::card_frame().show(ui, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    for (idx, item) in self.strategies.iter().enumerate() {
                        if !filter_q.is_empty() && !item.name.to_ascii_lowercase().contains(&filter_q) {
                            continue;
                        }
                        let is_active = self.running && self.active_strategy == item.name;
                        let is_testing = item.status == StrategyStatus::Testing;
                        let is_best = idx == 0 && item.passed > 0 && filter_q.is_empty();

                        let row_id = Id::new(("strat_row_hover", &item.name));
                        let prev_hover = ui.ctx().memory(|m| m.data.get_temp::<bool>(row_id).unwrap_or(false));
                        let hover_t = ui.ctx().animate_bool_with_time(row_id, prev_hover, 0.14);

                        let (base_bg, base_stroke) = if is_active {
                            (
                                Color32::from_rgba_unmultiplied(16, 185, 129, 24),
                                ACCENT_EMERALD,
                            )
                        } else if is_testing {
                            let pulse = (time * 5.0).sin() * 0.5 + 0.5;
                            (
                                Color32::from_rgba_unmultiplied(99, 102, 241, (20.0 + pulse * 20.0) as u8),
                                lerp_color(ACCENT_INDIGO, ACCENT_INDIGO_LT, pulse),
                            )
                        } else {
                            (BG_CARD_ALT, BORDER_SUBTLE)
                        };

                        let row_bg = if is_active || is_testing {
                            base_bg
                        } else {
                            lerp_color(base_bg, Color32::from_rgb(30, 42, 66), hover_t)
                        };
                        let row_stroke = Stroke::new(
                            1.0_f32,
                            if is_active || is_testing {
                                base_stroke
                            } else {
                                lerp_color(base_stroke, BORDER_BRIGHT, hover_t)
                            },
                        );

                        let frame_resp = Frame::none()
                            .fill(row_bg)
                            .stroke(row_stroke)
                            .rounding(Rounding::same(10.0))
                            .inner_margin(Margin::symmetric(12.0, 8.0))
                            .show(ui, |ui| {
                                let name_w = (ui.available_width() - 425.0).max(150.0);
                                ui.horizontal(|ui| {
                                    ui.allocate_ui_with_layout(
                                        Vec2::new(name_w, 24.0),
                                        Layout::left_to_right(Align::Center),
                                        |ui| {
                                            if is_best {
                                                badge_pill(
                                                    ui,
                                                    "ЛУЧШАЯ",
                                                    ACCENT_EMERALD_DARK,
                                                    ACCENT_EMERALD_LT,
                                                    ACCENT_EMERALD_LT,
                                                );
                                            }
                                            ui.label(
                                                RichText::new(&item.name)
                                                    .strong()
                                                    .color(if is_active {
                                                        ACCENT_EMERALD_LT
                                                    } else if is_testing {
                                                        ACCENT_INDIGO_LT
                                                    } else {
                                                        TEXT_PRIMARY
                                                    }),
                                            );
                                        },
                                    );

                                    let (st_txt, st_col) = match item.status {
                                        StrategyStatus::Pending => ("Не проверено", TEXT_MUTED),
                                        StrategyStatus::Testing => ("Тест...", ACCENT_INDIGO_LT),
                                        StrategyStatus::Ok => ("Работает", ACCENT_EMERALD_LT),
                                        StrategyStatus::Partial => ("Частично", ACCENT_AMBER),
                                        StrategyStatus::Failed => ("Нет ответа", ACCENT_ROSE),
                                        StrategyStatus::Error => ("Ошибка", ACCENT_ROSE),
                                    };
                                    let hover_reason = if !item.error_msg.is_empty() {
                                        Some(item.error_msg.clone())
                                    } else {
                                        match item.status {
                                            StrategyStatus::Error => Some(
                                                "Ошибка запуска winws.exe — проверьте права администратора или запустите скан заново".to_string(),
                                            ),
                                            StrategyStatus::Failed => Some(
                                                "Ни один сервер Discord/YouTube не ответил на этой стратегии".to_string(),
                                            ),
                                            _ => None,
                                        }
                                    };

                                    let st_resp = ui
                                        .allocate_ui_with_layout(
                                            Vec2::new(88.0, 22.0),
                                            Layout::left_to_right(Align::Center),
                                            |ui| {
                                                if is_testing {
                                                    let (sr, _) = ui.allocate_exact_size(
                                                        Vec2::splat(14.0),
                                                        Sense::hover(),
                                                    );
                                                    draw_spinner(
                                                        ui.painter(),
                                                        sr.center(),
                                                        5.0,
                                                        time,
                                                        ACCENT_INDIGO_LT,
                                                    );
                                                }
                                                let lbl_resp = ui.add(
                                                    egui::Label::new(
                                                        RichText::new(st_txt)
                                                            .size(12.0)
                                                            .strong()
                                                            .color(st_col),
                                                    )
                                                    .sense(Sense::hover()),
                                                );
                                                if let Some(ref reason) = hover_reason {
                                                    lbl_resp.on_hover_text(reason);
                                                }
                                            },
                                        )
                                        .response
                                        .interact(Sense::hover());
                                    if let Some(ref reason) = hover_reason {
                                        st_resp.on_hover_text(reason);
                                    }

                                    let avail = if item.total > 0 {
                                        format!("{}/{}", item.passed, item.total)
                                    } else {
                                        "—".into()
                                    };
                                    ui.add_sized(
                                        Vec2::new(46.0, 22.0),
                                        egui::Label::new(RichText::new(avail).color(TEXT_SECONDARY)),
                                    );

                                    ui.allocate_ui_with_layout(
                                        Vec2::new(82.0, 22.0),
                                        Layout::left_to_right(Align::Center),
                                        |ui| {
                                            if let Some(ds) = item.discord_ok {
                                                let (t, c) = if ds {
                                                    ("DS✓", ACCENT_EMERALD_LT)
                                                } else {
                                                    ("DS✗", ACCENT_ROSE)
                                                };
                                                ui.label(RichText::new(t).size(11.5).strong().color(c));
                                            }
                                            if let Some(yt) = item.youtube_ok {
                                                let (t, c) = if yt {
                                                    ("YT✓", ACCENT_EMERALD_LT)
                                                } else {
                                                    ("YT✗", ACCENT_ROSE)
                                                };
                                                ui.label(RichText::new(t).size(11.5).strong().color(c));
                                            }
                                        },
                                    );

                                    let ping_txt = item
                                        .avg_ping_ms
                                        .map(|ms| format!("{ms:.0} ms"))
                                        .unwrap_or_else(|| "—".into());
                                    ui.add_sized(
                                        Vec2::new(62.0, 22.0),
                                        egui::Label::new(
                                            RichText::new(ping_txt).monospace().color(TEXT_PRIMARY),
                                        ),
                                    );

                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        let btn = egui::Button::new(
                                            RichText::new(if is_active { "Активна" } else { "Включить" })
                                                .strong()
                                                .size(12.0)
                                                .color(if is_active {
                                                    ACCENT_EMERALD_DARK
                                                } else {
                                                    TEXT_PRIMARY
                                                }),
                                        )
                                        .fill(if is_active {
                                            ACCENT_EMERALD_LT
                                        } else {
                                            Color32::from_rgb(38, 52, 79)
                                        })
                                        .rounding(Rounding::same(8.0))
                                        .min_size(Vec2::new(88.0, 28.0));
                                        if ui.add_enabled(!self.is_scanning, btn).clicked() {
                                            to_apply = Some(item.name.clone());
                                        }
                                    });
                                });
                            });

                        let is_hovered = frame_resp.response.hovered() || ui.rect_contains_pointer(frame_resp.response.rect);
                        ui.ctx().memory_mut(|m| m.data.insert_temp(row_id, is_hovered));
                    }
                });
        });

        if let Some(name) = to_apply {
            self.apply_strategy(&name);
        }
    }

    fn draw_settings(&mut self, ui: &mut Ui) {
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                Self::card_frame().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Ядро zapret-discord-youtube")
                                .size(15.5)
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let engine = detect_engine_label(self.zapret_dir.as_deref());
                            badge_pill(ui, engine, ACCENT_INDIGO_LT, BG_CARD_ALT, BORDER_SUBTLE);
                        });
                    });
                    ui.add_space(6.0);
                    let path_str = self
                        .zapret_dir
                        .as_ref()
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|| "Папка не найдена".into());

                    Frame::none()
                        .fill(BG_TRACK)
                        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                        .rounding(Rounding::same(8.0))
                        .inner_margin(Margin::symmetric(12.0, 8.0))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(RichText::new(path_str).monospace().size(12.0).color(TEXT_SECONDARY));
                        });

                    ui.add_space(10.0);
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("Выбрать папку…").clicked() {
                            if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                                if has_winws_binary(&folder) {
                                    self.config.zapret_dir = folder.display().to_string();
                                    self.config.save();
                                    self.zapret_dir = Some(folder);
                                    self.refresh_dir_settings();
                                    self.log("Папка zapret обновлена");
                                } else {
                                    self.log("❌ В выбранной папке нет bin\\winws.exe или bin\\winws2.exe");
                                }
                            }
                        }

                        let dl_btn = egui::Button::new(if self.is_downloading {
                            "Скачивание Zapret 2..."
                        } else {
                            "Скачать / Обновить Zapret 2 с GitHub"
                        });
                        if ui
                            .add_enabled(!self.is_downloading && !self.is_scanning, dl_btn)
                            .clicked()
                        {
                            self.start_download_zapret();
                        }

                        if ui.button("Обновить ipset-all.txt").clicked() {
                            if let Some(ref dir) = self.zapret_dir {
                                match update_ipset_list(dir) {
                                    Ok(msg) => {
                                        self.ipset_mode = get_ipset_mode(dir);
                                        self.log(msg);
                                    }
                                    Err(err) => self.log(format!("❌ {err}")),
                                }
                            }
                        }
                    });
                });

                ui.add_space(10.0);

                Self::card_frame().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Обновление Zapret Control (GitHub)")
                                .size(15.5)
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            badge_pill(
                                ui,
                                &format!("v{DISPLAY_VERSION}"),
                                ACCENT_EMERALD_LT,
                                BG_CARD_ALT,
                                BORDER_SUBTLE,
                            );
                        });
                    });
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(&self.update_status_text)
                            .size(12.5)
                            .color(if self.available_update.is_some() {
                                ACCENT_EMERALD_LT
                            } else {
                                TEXT_SECONDARY
                            }),
                    );
                    ui.add_space(8.0);
                    let mut do_check = false;
                    let mut do_update = false;
                    let avail_info = self.available_update.clone();
                    ui.horizontal_wrapped(|ui| {
                        let manual_check = self.is_checking_update && !self.update_check_silent;
                        let chk_btn = egui::Button::new(if manual_check {
                            "Проверка..."
                        } else {
                            "Проверить обновления"
                        });
                        if ui
                            .add_enabled(!manual_check && !self.is_updating_app, chk_btn)
                            .clicked()
                        {
                            do_check = true;
                        }
                        if let Some(ref info) = avail_info {
                            let upd_btn = egui::Button::new(
                                RichText::new(if self.is_updating_app {
                                    "Установка..."
                                } else {
                                    "Установить обновление и перезапустить"
                                })
                                .strong()
                                .color(ACCENT_EMERALD_DARK),
                            )
                            .fill(ACCENT_EMERALD_LT);
                            if ui
                                .add_enabled(!self.is_updating_app && !self.is_scanning, upd_btn)
                                .clicked()
                            {
                                do_update = true;
                            }
                            ui.hyperlink_to("Открыть релиз на GitHub", &info.html_url);
                        }
                    });
                    if do_check {
                        self.start_check_app_update(false);
                    } else if do_update {
                        self.start_apply_app_update();
                    }
                });

                ui.add_space(10.0);

                Self::card_frame().show(ui, |ui| {
                    ui.label(
                        RichText::new("Поведение приложения")
                            .size(15.5)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    ui.add_space(6.0);
                    if ui
                        .checkbox(&mut self.autostart, "Автозапуск программы с Windows (в трее)")
                        .changed()
                    {
                        match set_autostart(self.autostart) {
                            Ok(msg) => self.log(msg),
                            Err(err) => {
                                self.log(format!("❌ {err}"));
                                self.autostart = is_autostart_enabled();
                            }
                        }
                    }
                    if ui
                        .checkbox(
                            &mut self.config.auto_start_zapret,
                            "Автоматически включать Запрет при запуске программы",
                        )
                        .changed()
                    {
                        self.config.save();
                    }
                    if ui
                        .checkbox(
                            &mut self.config.minimize_to_tray,
                            "Сворачивать в трей при закрытии окна",
                        )
                        .changed()
                    {
                        self.config.save();
                    }
                    if ui
                        .checkbox(
                            &mut self.config.watchdog_enabled,
                            "Авто-переключение при отвале (Watchdog, проверка каждые 30 сек)",
                        )
                        .changed()
                    {
                        self.config.save();
                    }
                });

                ui.add_space(10.0);

                Self::card_frame().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Заблокированные сайты и свой список")
                                .size(15.5)
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let (lbl, col, bg) = if self.ipset_mode == IpsetMode::Any {
                                (
                                    "Все сайты открыты (IPSet Any)",
                                    ACCENT_EMERALD_LT,
                                    Color32::from_rgba_unmultiplied(16, 185, 129, 22),
                                )
                            } else {
                                (
                                    "Только по списку",
                                    ACCENT_AMBER,
                                    Color32::from_rgba_unmultiplied(245, 158, 11, 22),
                                )
                            };
                            badge_pill(ui, lbl, col, bg, BORDER_SUBTLE);
                        });
                    });
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("Вставьте любую ссылку или домен — Zapret сам выделит адрес и добавит его в list-general-user.txt. В режиме IPSet Any открываются даже сайты вне списка (кроме RU-исключений).")
                            .size(12.0)
                            .color(TEXT_SECONDARY),
                    );
                    ui.add_space(8.0);

                    let mut submit_domain = false;
                    ui.horizontal(|ui| {
                        let input_w = (ui.available_width() - 252.0).max(140.0);
                        let resp = ui.add_sized(
                            Vec2::new(input_w, 32.0),
                            egui::TextEdit::singleline(&mut self.custom_domain_input)
                                .hint_text("https://ultimaker.com/software/ultimaker-cura/ или site.com"),
                        );
                        if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            submit_domain = true;
                        }
                        let add_btn = egui::Button::new(
                            RichText::new("Добавить сайт").strong().color(Color32::WHITE),
                        )
                        .fill(ACCENT_INDIGO)
                        .rounding(Rounding::same(8.0))
                        .min_size(Vec2::new(130.0, 32.0));
                        if ui.add(add_btn).clicked() {
                            submit_domain = true;
                        }
                        let test_btn = egui::Button::new(RichText::new(if self.is_testing_domain {
                            "Проверка..."
                        } else {
                            "Проверить"
                        }))
                        .fill(BG_CARD_ALT)
                        .rounding(Rounding::same(8.0))
                        .min_size(Vec2::new(96.0, 32.0));
                        if ui
                            .add_enabled(
                                !self.is_testing_domain && !self.custom_domain_input.trim().is_empty(),
                                test_btn,
                            )
                            .clicked()
                        {
                            let raw = self.custom_domain_input.clone();
                            let (tx, rx) = channel();
                            self.is_testing_domain = true;
                            self.domain_test_rx = Some(rx);
                            self.domain_test_status = None;
                            std::thread::spawn(move || {
                                let _ = tx.send(test_single_domain(&raw));
                            });
                        }
                    });

                    if let Some((ok, ref msg)) = self.domain_test_status {
                        ui.add_space(4.0);
                        ui.label(RichText::new(msg).size(12.0).color(if ok {
                            ACCENT_EMERALD
                        } else {
                            ACCENT_ROSE
                        }));
                    }

                    if submit_domain {
                        if let Some(dir) = self.zapret_dir.clone() {
                            let raw = self.custom_domain_input.clone();
                            match add_user_domain(&dir, &raw) {
                                Ok((domain, added)) => {
                                    self.custom_domain_input.clear();
                                    self.user_domains = list_user_domains(&dir);
                                    if added {
                                        self.log(format!("🌐 Сайт {domain} добавлен в list-general-user.txt"));
                                        if self.running {
                                            let s = self.active_strategy.clone();
                                            self.apply_strategy(&s);
                                        }
                                    } else {
                                        self.log(format!("ℹ Сайт {domain} уже есть в списке"));
                                    }
                                }
                                Err(err) => self.log(format!("❌ {err}")),
                            }
                        }
                    }

                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.button("🎮 Применить фикс для Rust (Game Filter + EAC/Facepunch)").clicked() {
                            self.apply_rust_preset();
                        }
                        if self.ipset_mode != IpsetMode::Any {
                            if ui
                                .button("Включить обход всех заблокированных сайтов (IPSet Any)")
                                .clicked()
                            {
                                if let Some(dir) = self.zapret_dir.clone() {
                                    match ensure_all_blocked_sites_enabled(&dir) {
                                        Ok(_) => {
                                            self.ipset_mode = get_ipset_mode(&dir);
                                            self.user_domains = list_user_domains(&dir);
                                            self.config.unlock_all_sites_applied = true;
                                            self.config.save();
                                            self.log("🌐 Включён обход всех заблокированных сайтов (IPSet Any)".to_string());
                                            if self.running {
                                                let s = self.active_strategy.clone();
                                                self.apply_strategy(&s);
                                            }
                                        }
                                        Err(err) => self.log(format!("❌ {err}")),
                                    }
                                }
                            }
                        }
                    });

                    ui.add_space(8.0);
                    let mut to_remove: Option<String> = None;
                    egui::ScrollArea::vertical()
                        .id_salt("user_domains_scroll")
                        .max_height(135.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 4.0;
                            for d in &self.user_domains {
                                Frame::none()
                                    .fill(BG_TRACK)
                                    .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                                    .rounding(Rounding::same(8.0))
                                    .inner_margin(Margin::symmetric(10.0, 5.0))
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                RichText::new(d)
                                                    .monospace()
                                                    .size(12.0)
                                                    .color(TEXT_PRIMARY),
                                            );
                                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                if ui.small_button("Удалить").clicked() {
                                                    to_remove = Some(d.clone());
                                                }
                                            });
                                        });
                                    });
                            }
                        });
                    if let Some(dom) = to_remove {
                        if let Some(dir) = self.zapret_dir.clone() {
                            match remove_user_domain(&dir, &dom) {
                                Ok(true) => {
                                    self.user_domains = list_user_domains(&dir);
                                    self.log(format!("🗑 Сайт {dom} удалён из списка"));
                                    if self.running {
                                        let s = self.active_strategy.clone();
                                        self.apply_strategy(&s);
                                    }
                                }
                                Ok(false) => {}
                                Err(err) => self.log(format!("❌ {err}")),
                            }
                        }
                    }
                });
            });
    }

    fn draw_logs(&mut self, ui: &mut Ui) {
        let mut copy_clicked = false;
        let just_copied = self
            .copied_log_until
            .map(|t| Instant::now() < t)
            .unwrap_or(false);

        Self::card_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Журнал событий")
                        .size(16.0)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Очистить").clicked() {
                        self.logs.clear();
                    }
                    if ui
                        .button(if just_copied { "Скопировано!" } else { "Копировать" })
                        .clicked()
                    {
                        copy_clicked = true;
                    }
                });
            });
            ui.add_space(8.0);

            Frame::none()
                .fill(BG_TRACK)
                .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                .rounding(Rounding::same(10.0))
                .inner_margin(Margin::same(12.0))
                .show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .stick_to_bottom(true)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 4.0;
                            for line in &self.logs {
                                let col = if line.contains("❌") {
                                    ACCENT_ROSE
                                } else if line.contains("⚠") || line.contains("⏹") {
                                    ACCENT_AMBER
                                } else if line.contains("✅") || line.contains("🏆") {
                                    ACCENT_EMERALD_LT
                                } else if line.contains("⚡") || line.contains("🎉") {
                                    ACCENT_INDIGO_LT
                                } else {
                                    Color32::from_rgb(203, 213, 225)
                                };
                                ui.label(RichText::new(line).monospace().size(12.0).color(col));
                            }
                        });
                });
        });

        if copy_clicked {
            ui.ctx().copy_text(self.logs.join("\n"));
            self.copied_log_until = Some(Instant::now() + Duration::from_secs(2));
        }
    }
}

impl eframe::App for ZapretApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_background(ctx);

        if ctx.input(|i| i.viewport().close_requested()) && !self.allow_exit {
            if self.config.minimize_to_tray {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            } else {
                self.scan_cancel.store(true, Ordering::Relaxed);
                self.tray_icon = None;
                let _ = stop_zapret();
            }
        }

        egui::SidePanel::left("sidebar")
            .resizable(false)
            .exact_width(225.0)
            .frame(
                Frame::none()
                    .fill(BG_SIDEBAR)
                    .stroke(Stroke::new(1.0_f32, Color32::from_rgb(24, 34, 54)))
                    .inner_margin(Margin::same(14.0)),
            )
            .show(ctx, |ui| {
                self.draw_sidebar(ui);
            });

        let tab_t = (self.tab_anim_start.elapsed().as_secs_f32() / 0.22).clamp(0.0, 1.0);
        let tab_ease = ease_out_cubic(tab_t);
        let is_tab_animating = tab_t < 1.0;

        egui::CentralPanel::default()
            .frame(
                Frame::none()
                    .fill(BG_CANVAS)
                    .inner_margin(Margin::same(18.0)),
            )
            .show(ctx, |ui| {
                ui.set_opacity(0.35 + 0.65 * tab_ease);
                if is_tab_animating {
                    let slide = (1.0 - tab_ease) * 10.0;
                    if self.tab_slide_dir >= 0.0 {
                        ui.add_space(slide);
                    }
                }
                match self.tab {
                    Tab::Dashboard => self.draw_dashboard(ui),
                    Tab::Strategies => self.draw_strategies(ui),
                    Tab::Settings => self.draw_settings(ui),
                    Tab::Logs => self.draw_logs(ui),
                }
            });

        let ping_animating = self
            .ping_anim_start
            .map(|t| t.elapsed() < Duration::from_millis(550))
            .unwrap_or(false);
        let recent_interaction = self.last_interaction.elapsed() < Duration::from_millis(450);
        let is_minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(false));

        let manual_check = self.is_checking_update && !self.update_check_silent;
        if is_tab_animating
            || ping_animating
            || recent_interaction
            || self.is_scanning
            || self.is_pinging
            || self.is_downloading
            || manual_check
            || self.is_updating_app
            || self.pending_restart_exit_at.is_some()
        {
            ctx.request_repaint();
        } else if self.running && !is_minimized {
            ctx.request_repaint_after(Duration::from_millis(24));
        } else {
            ctx.request_repaint_after(Duration::from_millis(450));
        }
    }
}

impl Drop for ZapretApp {
    fn drop(&mut self) {
        self.tray_icon = None;
    }
}

fn load_window_icon() -> Option<egui::IconData> {
    let bytes = include_bytes!("../assets/zapret.png");
    let img = image::load_from_memory(bytes).ok()?.into_rgba8();
    let (width, height) = img.dimensions();
    Some(egui::IconData {
        rgba: img.into_raw(),
        width,
        height,
    })
}

fn main() -> eframe::Result<()> {
    if is_another_instance_running() {
        std::thread::sleep(Duration::from_millis(850));
        if is_another_instance_running() {
            return Ok(());
        }
    }
    let start_minimized = std::env::args().any(|a| a == "--minimized");
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([980.0, 690.0])
        .with_min_inner_size([900.0, 620.0])
        .with_visible(!start_minimized);
    if let Some(icon) = load_window_icon() {
        viewport = viewport.with_icon(Arc::new(icon));
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "Zapret Control",
        options,
        Box::new(|cc| Ok(Box::new(ZapretApp::new(cc)))),
    )
}
