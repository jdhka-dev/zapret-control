#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod appearance;
mod notifications;
mod backend;
mod background;
mod navigation;
mod dashboard;
mod strategies;
mod settings;
mod logs;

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
    full_size: Vec2,
    was_maximized: bool,
    notice: Option<(String, Instant)>,
    pending_notice: Option<String>,
    notification_result: Option<(Receiver<String>, bool)>,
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
    fn new(cc: &eframe::CreationContext<'_>, config: AppConfig) -> Self {
        cleanup_old_self_update();
        configure_fonts(&cc.egui_ctx);
        Self::configure_style(&cc.egui_ctx, config.accent);
        let logo_tex = load_logo_texture(&cc.egui_ctx);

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
            full_size: appearance::FULL_SIZE,
            was_maximized: false,
            notice: None,
            pending_notice: None,
            notification_result: None,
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

    fn configure_style(ctx: &egui::Context, index: usize) {
        let (accent, light) = appearance::palette(index);
        ctx.set_theme(egui::Theme::Dark);
        let mut style = (*ctx.style_of(egui::Theme::Dark)).clone();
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

        visuals.selection.bg_fill = accent;
        visuals.selection.stroke = Stroke::new(1.0_f32, light);
        style.visuals = visuals;
        ctx.set_style_of(egui::Theme::Dark, style);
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
            if !self.is_scanning && self.pending_notice.is_none() {
                self.notify(if now_running { "Запрет включён" } else { "Запрет выключен" });
            }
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
            self.notify("Выберите папку zapret в настройках");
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
                self.notify("Не удалось запустить стратегию. Откройте журнал");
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

        let tab_t = (self.tab_anim_start.elapsed().as_secs_f32() / 0.22).clamp(0.0, 1.0);
        let tab_ease = ease_out_cubic(tab_t);
        let is_tab_animating = tab_t < 1.0;

        if self.config.compact {
            self.draw_compact(ctx);
        } else {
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
        }
        self.draw_notice(ctx);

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
    let config = AppConfig::load();
    let (size, minimum) = appearance::dimensions(config.compact);
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size(size)
        .with_min_inner_size(minimum)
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
        Box::new(|cc| Ok(Box::new(ZapretApp::new(cc, config)))),
    )
}
