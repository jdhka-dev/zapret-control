#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod backend;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

use backend::{
    benchmark_detailed, check_app_update, cleanup_old_self_update, download_and_apply_app_update,
    download_latest_zapret, find_zapret_dir, get_game_filter, get_ipset_mode, has_winws_binary,
    is_autostart_enabled, is_winws_running, list_strategies, load_quick_check_targets,
    scan_all_strategies, set_autostart, set_game_filter, set_ipset_mode, start_zapret,
    stop_zapret, update_ipset_list, AppConfig, AppUpdateInfo, CachedScanResult, GameFilterMode,
    IpsetMode, ScanEvent, StrategyResult, StrategyStatus, APP_VERSION,
};
use chrono::Local;
use eframe::egui::{self, Color32, RichText, Rounding, Stroke, Vec2};
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon as TrayIconData, MouseButton, TrayIcon, TrayIconBuilder, TrayIconEvent};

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
        (16u8, 185u8, 129u8) // emerald
    } else {
        (239u8, 68u8, 68u8) // rose
    };

    for y in 0..size {
        for x in 0..size {
            let dx = x as f32 - center;
            let dy = y as f32 - center;
            let dist = (dx * dx + dy * dy).sqrt();
            let idx = ((y * size + x) * 4) as usize;
            if dist <= 14.5 && dist >= 11.5 {
                rgba[idx] = fr;
                rgba[idx + 1] = fg;
                rgba[idx + 2] = fb;
                rgba[idx + 3] = 255;
            } else if dist < 11.5 && dist >= 7.5 {
                rgba[idx] = 15;
                rgba[idx + 1] = 23;
                rgba[idx + 2] = 42;
                rgba[idx + 3] = 255;
            } else if dist < 7.5 {
                rgba[idx] = fr;
                rgba[idx + 1] = fg;
                rgba[idx + 2] = fb;
                rgba[idx + 3] = 255;
            }
        }
    }
    TrayIconData::from_rgba(rgba, size, size).expect("tray icon rgba")
}

struct ZapretApp {
    config: AppConfig,
    zapret_dir: Option<PathBuf>,
    tab: Tab,
    running: bool,
    active_strategy: String,
    last_status_check: Instant,

    // Strategies & Scan
    strategies: Vec<StrategyResult>,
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
    update_check_rx: Option<Receiver<Result<Option<AppUpdateInfo>, String>>>,
    available_update: Option<AppUpdateInfo>,
    update_status_text: String,
    is_updating_app: bool,
    app_update_rx: Option<Receiver<Result<PathBuf, String>>>,
    running_before_scan: bool,
    strategy_before_scan: String,

    // Settings state
    game_filter: GameFilterMode,
    gf_tcp: String,
    gf_udp: String,
    ipset_mode: IpsetMode,
    autostart: bool,

    // Logs
    logs: Vec<String>,

    // Tray
    tray_icon: Option<TrayIcon>,
    tray_toggle_item: MenuItem,
    tray_toggle_id: tray_icon::menu::MenuId,
    tray_scan_id: tray_icon::menu::MenuId,
    tray_show_id: tray_icon::menu::MenuId,
    tray_exit_id: tray_icon::menu::MenuId,
    allow_exit: bool,
}

impl ZapretApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        cleanup_old_self_update();
        Self::configure_style(&cc.egui_ctx);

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

        // Build tray menu
        let menu = Menu::new();
        let item_toggle = MenuItem::new(
            if running { "Выключить Запрет" } else { "Включить Запрет" },
            true,
            None,
        );
        let item_scan = MenuItem::new("Скан самых быстрых путей", true, None);
        let item_show = MenuItem::new("Открыть окно", true, None);
        let item_exit = MenuItem::new("Выход", true, None);

        let tray_toggle_id = item_toggle.id().clone();
        let tray_scan_id = item_scan.id().clone();
        let tray_show_id = item_show.id().clone();
        let tray_exit_id = item_exit.id().clone();

        let _ = menu.append(&item_toggle);
        let _ = menu.append(&item_scan);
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
            zapret_dir,
            tab: Tab::Dashboard,
            running,
            active_strategy: active_strategy.clone(),
            last_status_check: Instant::now(),
            strategies: Vec::new(),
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
            update_check_rx: None,
            available_update: None,
            update_status_text: format!("Текущая версия: v{APP_VERSION}"),
            is_updating_app: false,
            app_update_rx: None,
            running_before_scan: running,
            strategy_before_scan: active_strategy.clone(),
            game_filter,
            gf_tcp,
            gf_udp,
            ipset_mode,
            autostart,
            logs: Vec::new(),
            tray_icon,
            tray_toggle_item: item_toggle,
            tray_toggle_id,
            tray_scan_id,
            tray_show_id,
            tray_exit_id,
            allow_exit: false,
        };

        if let Some(ref dir) = app.zapret_dir {
            app.log(format!("Найдена папка zapret: {}", dir.display()));
            app.reload_strategies();
            if app.config.auto_start_zapret && !app.running {
                let strat = app.active_strategy.clone();
                app.log(format!("Автозапуск Запрета ({strat})..."));
                app.apply_strategy(&strat);
            }
        } else {
            app.log("⚠ Папка zapret не найдена — автоматически скачиваю последний релиз с GitHub...");
            app.start_download_zapret();
        }
        app.start_check_app_update(true);
        app
    }

    fn configure_style(ctx: &egui::Context) {
        let mut visuals = egui::Visuals::dark();
        visuals.panel_fill = Color32::from_rgb(11, 15, 23);
        visuals.window_fill = Color32::from_rgb(11, 15, 23);
        visuals.extreme_bg_color = Color32::from_rgb(15, 23, 42);
        visuals.widgets.noninteractive.bg_fill = Color32::from_rgb(19, 26, 38);
        visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(34, 45, 64));
        visuals.widgets.inactive.bg_fill = Color32::from_rgb(30, 41, 59);
        visuals.widgets.hovered.bg_fill = Color32::from_rgb(51, 65, 85);
        visuals.widgets.active.bg_fill = Color32::from_rgb(71, 85, 105);
        visuals.widgets.inactive.rounding = Rounding::same(8.0);
        visuals.widgets.hovered.rounding = Rounding::same(8.0);
        visuals.widgets.active.rounding = Rounding::same(8.0);
        visuals.selection.bg_fill = Color32::from_rgb(99, 102, 241);
        ctx.set_visuals(visuals);
    }

    fn log(&mut self, msg: impl Into<String>) {
        let ts = Local::now().format("%H:%M:%S");
        self.logs.push(format!("[{ts}] {}", msg.into()));
        if self.logs.len() > 200 {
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
            let (status, passed, total, avg_ping_ms) = if let Some(c) = cached {
                let st = match c.status.as_str() {
                    "ok" => StrategyStatus::Ok,
                    "partial" => StrategyStatus::Partial,
                    "failed" => StrategyStatus::Failed,
                    "error" => StrategyStatus::Error,
                    _ => StrategyStatus::Pending,
                };
                (st, c.passed, c.total, c.avg_ping_ms)
            } else {
                (StrategyStatus::Pending, 0, 0, None)
            };
            self.strategies.push(StrategyResult {
                name,
                status,
                passed,
                total,
                avg_ping_ms,
                error_msg: String::new(),
            });
        }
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
                self.log(format!("✅ Запущена стратегия: {chosen}"));
            }
            Err(err) => {
                self.log(format!("❌ {err}"));
            }
        }
        self.refresh_process_state();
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
        self.tab = Tab::Strategies;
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
        self.update_status_text = "Проверка обновлений на GitHub...".to_string();
        if !silent {
            self.log("🔎 Проверка обновлений Zapret Control на GitHub...");
        }
        let (tx, rx) = channel();
        self.update_check_rx = Some(rx);
        std::thread::spawn(move || {
            let res = check_app_update();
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
        self.update_status_text = format!("Скачивание и установка {}...", info.tag);
        self.log(format!("⬇ Скачиваю обновление {} с GitHub...", info.tag));
        let (tx, rx) = channel();
        self.app_update_rx = Some(rx);
        std::thread::spawn(move || {
            let res = download_and_apply_app_update(&info);
            let _ = tx.send(res);
        });
    }

    fn poll_background(&mut self, ctx: &egui::Context) {
        // Poll scan events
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
                        // Preserve untested strategies if scan was cancelled early
                        let mut merged = sorted.clone();
                        for existing in &self.strategies {
                            if !merged.iter().any(|r| r.name == existing.name) {
                                merged.push(existing.clone());
                            }
                        }
                        self.strategies = merged;

                        // Cache results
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
                                },
                            );
                        }
                        self.config.save();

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

        // Poll quick ping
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

        // Poll zapret download
        if let Some(ref rx) = self.download_rx {
            match rx.try_recv() {
                Ok(Ok(dir)) => {
                    self.is_downloading = false;
                    self.download_rx = None;
                    self.config.zapret_dir = dir.display().to_string();
                    self.config.save();
                    self.zapret_dir = Some(dir.clone());
                    self.refresh_dir_settings();
                    self.log(format!("✅ zapret скачан и распакован: {}", dir.display()));
                    if self.config.auto_start_zapret && !self.running {
                        let strat = self.active_strategy.clone();
                        self.apply_strategy(&strat);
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

        // Poll app update check
        if let Some(ref rx) = self.update_check_rx {
            match rx.try_recv() {
                Ok(Ok(Some(info))) => {
                    self.is_checking_update = false;
                    self.update_check_rx = None;
                    self.update_status_text = format!(
                        "Доступна новая версия {} (установлена v{APP_VERSION})",
                        info.tag
                    );
                    self.log(format!(
                        "🎉 Вышло обновление Zapret Control: {} (установлена v{APP_VERSION})",
                        info.tag
                    ));
                    self.available_update = Some(info);
                    ctx.request_repaint();
                }
                Ok(Ok(None)) => {
                    self.is_checking_update = false;
                    self.update_check_rx = None;
                    self.available_update = None;
                    self.update_status_text = format!("Установлена последняя версия (v{APP_VERSION})");
                    ctx.request_repaint();
                }
                Ok(Err(err)) => {
                    self.is_checking_update = false;
                    self.update_check_rx = None;
                    self.update_status_text = format!("Ошибка проверки: {err}");
                    self.log(format!("⚠ {err}"));
                    ctx.request_repaint();
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.is_checking_update = false;
                    self.update_check_rx = None;
                    ctx.request_repaint();
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }

        // Poll app self-update download/install
        if let Some(ref rx) = self.app_update_rx {
            match rx.try_recv() {
                Ok(Ok(_path)) => {
                    self.is_updating_app = false;
                    self.app_update_rx = None;
                    self.log("✅ Обновление установлено, перезапуск...");
                    self.allow_exit = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                Ok(Err(err)) => {
                    self.is_updating_app = false;
                    self.app_update_rx = None;
                    self.update_status_text = format!("Ошибка обновления: {err}");
                    self.log(format!("❌ {err}"));
                    ctx.request_repaint();
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.is_updating_app = false;
                    self.app_update_rx = None;
                    ctx.request_repaint();
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }

        // Poll Tray Menu Events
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
                let _ = stop_zapret();
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }

        // Poll Tray Double-Click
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

        // Periodic status check
        if self.last_status_check.elapsed() >= Duration::from_millis(1200) {
            self.last_status_check = Instant::now();
            self.refresh_process_state();
        }
    }

    // ------------------------------------------------------------------
    // UI Sections
    // ------------------------------------------------------------------
    fn card_frame() -> egui::Frame {
        egui::Frame::none()
            .fill(Color32::from_rgb(19, 26, 38))
            .stroke(Stroke::new(1.0_f32, Color32::from_rgb(34, 45, 64)))
            .rounding(Rounding::same(12.0))
            .inner_margin(egui::Margin::same(16.0))
    }

    fn draw_sidebar(&mut self, ui: &mut egui::Ui) {
        ui.vertical(|ui| {
            ui.set_width(185.0);
            ui.add_space(6.0);
            ui.label(
                RichText::new("ZAPRET")
                    .size(20.0)
                    .strong()
                    .color(Color32::from_rgb(248, 250, 252)),
            );
            ui.label(
                RichText::new(format!("DPI Bypass Control • v{APP_VERSION}"))
                    .size(11.5)
                    .color(Color32::from_rgb(148, 163, 184)),
            );
            ui.add_space(12.0);

            // Status pill
            let (dot_col, status_txt) = if self.is_scanning {
                (Color32::from_rgb(129, 140, 248), "СКАНИРОВАНИЕ")
            } else if self.running {
                (Color32::from_rgb(16, 185, 129), "АКТИВЕН")
            } else {
                (Color32::from_rgb(239, 68, 68), "ВЫКЛЮЧЕН")
            };

            egui::Frame::none()
                .fill(Color32::from_rgb(15, 23, 42))
                .stroke(Stroke::new(1.0_f32, dot_col))
                .rounding(Rounding::same(8.0))
                .inner_margin(egui::Margin::symmetric(10.0, 6.0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("●").color(dot_col).size(13.0));
                        ui.label(RichText::new(status_txt).color(dot_col).strong().size(12.0));
                    });
                });

            ui.add_space(18.0);

            let nav_items = [
                (Tab::Dashboard, "🏠  Главная"),
                (Tab::Strategies, "⚡  Стратегии и скан"),
                (Tab::Settings, "⚙  Фильтры и настройки"),
                (Tab::Logs, "📜  Журнал"),
            ];
            for (t, label) in nav_items {
                let selected = self.tab == t;
                let btn = egui::Button::new(
                    RichText::new(label)
                        .size(13.5)
                        .color(if selected {
                            Color32::WHITE
                        } else {
                            Color32::from_rgb(148, 163, 184)
                        }),
                )
                .fill(if selected {
                    Color32::from_rgb(51, 65, 85)
                } else {
                    Color32::TRANSPARENT
                })
                .min_size(Vec2::new(180.0, 36.0));
                if ui.add(btn).clicked() {
                    self.tab = t;
                }
                ui.add_space(4.0);
            }

            let mut trigger_check = false;
            let mut trigger_update = false;
            let avail_tag = self.available_update.as_ref().map(|u| u.tag.clone());
            ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                ui.add_space(4.0);
                if let Some(tag) = avail_tag {
                    let upd_btn = egui::Button::new(
                        RichText::new(if self.is_updating_app {
                            "⏳ Обновление...".to_string()
                        } else {
                            format!("⬆ Обновить до {tag}")
                        })
                        .strong()
                        .size(12.5)
                        .color(Color32::from_rgb(2, 44, 34)),
                    )
                    .fill(Color32::from_rgb(52, 211, 153))
                    .min_size(Vec2::new(180.0, 34.0));
                    if ui
                        .add_enabled(!self.is_updating_app && !self.is_scanning, upd_btn)
                        .clicked()
                    {
                        trigger_update = true;
                    }
                } else {
                    let chk_btn = egui::Button::new(
                        RichText::new(if self.is_checking_update {
                            "⏳ Проверка..."
                        } else {
                            "↻ Проверить обновы"
                        })
                        .size(12.0)
                        .color(Color32::from_rgb(148, 163, 184)),
                    )
                    .fill(Color32::from_rgb(30, 41, 59))
                    .min_size(Vec2::new(180.0, 30.0));
                    if ui
                        .add_enabled(!self.is_checking_update && !self.is_updating_app, chk_btn)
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

    fn draw_dashboard(&mut self, ui: &mut egui::Ui) {
        if let Some(info) = self.available_update.clone() {
            let mut do_update = false;
            egui::Frame::none()
                .fill(Color32::from_rgb(16, 42, 36))
                .stroke(Stroke::new(1.0_f32, Color32::from_rgb(16, 185, 129)))
                .rounding(Rounding::same(12.0))
                .inner_margin(egui::Margin::symmetric(16.0, 10.0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new(format!(
                                    "🎉 Вышло обновление Zapret Control {} (у вас v{APP_VERSION})",
                                    info.tag
                                ))
                                .strong()
                                .size(14.0)
                                .color(Color32::from_rgb(110, 231, 183)),
                            );
                            if !info.notes.is_empty() {
                                let preview = info
                                    .notes
                                    .lines()
                                    .find(|l| !l.trim().is_empty())
                                    .unwrap_or("")
                                    .trim();
                                if !preview.is_empty() {
                                    ui.label(
                                        RichText::new(preview)
                                            .size(11.5)
                                            .color(Color32::from_rgb(209, 250, 229)),
                                    );
                                }
                            }
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let upd_btn = egui::Button::new(
                                RichText::new(if self.is_updating_app {
                                    "⏳ Установка..."
                                } else {
                                    "⬇ Обновить сейчас"
                                })
                                .strong()
                                .color(Color32::from_rgb(2, 44, 34)),
                            )
                            .fill(Color32::from_rgb(52, 211, 153))
                            .min_size(Vec2::new(155.0, 34.0));
                            if ui
                                .add_enabled(!self.is_updating_app && !self.is_scanning, upd_btn)
                                .clicked()
                            {
                                do_update = true;
                            }
                        });
                    });
                });
            ui.add_space(10.0);
            if do_update {
                self.start_apply_app_update();
            }
        }

        if self.is_downloading {
            Self::card_frame().show(ui, |ui| {
                ui.label(
                    RichText::new("⬇ Идёт скачивание zapret-discord-youtube с GitHub...")
                        .color(Color32::from_rgb(129, 140, 248)),
                );
            });
            ui.add_space(10.0);
        }

        // Hero Power Card
        Self::card_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    let title = if self.running {
                        "Обход DPI включён"
                    } else {
                        "Обход DPI выключен"
                    };
                    ui.label(RichText::new(title).size(20.0).strong());
                    ui.add_space(6.0);

                    let mut selected_strategy: Option<String> = None;
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Стратегия:")
                                .size(13.0)
                                .color(Color32::from_rgb(148, 163, 184)),
                        );
                        let mut current_label = self.active_strategy.clone();
                        if let Some(item) = self.strategies.iter().find(|s| s.name == self.active_strategy) {
                            if let Some(ms) = item.avg_ping_ms {
                                current_label = format!("{} ({ms:.0} ms)", item.name);
                            }
                        }
                        ui.add_enabled_ui(!self.is_scanning, |ui| {
                            egui::ComboBox::from_id_salt("dashboard_strategy_select")
                                .selected_text(current_label)
                                .width(260.0)
                                .show_ui(ui, |ui| {
                                    for item in &self.strategies {
                                        let label = match item.avg_ping_ms {
                                            Some(ms) if item.passed > 0 => {
                                                format!("{}  •  {}/{} ({ms:.0} ms)", item.name, item.passed, item.total)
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

                    ui.add_space(2.0);
                    ui.label(
                        RichText::new(format!("Последний пинг: {}", self.last_ping_summary))
                            .size(12.5)
                            .color(Color32::from_rgb(148, 163, 184)),
                    );
                });

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let (btn_txt, btn_col, txt_col) = if self.running {
                        (
                            "ВЫКЛЮЧИТЬ ЗАПРЕТ",
                            Color32::from_rgb(239, 68, 68),
                            Color32::WHITE,
                        )
                    } else {
                        (
                            "ВКЛЮЧИТЬ ЗАПРЕТ",
                            Color32::from_rgb(16, 185, 129),
                            Color32::from_rgb(2, 44, 34),
                        )
                    };
                    let power_btn = egui::Button::new(RichText::new(btn_txt).strong().size(14.5).color(txt_col))
                        .fill(btn_col)
                        .min_size(Vec2::new(195.0, 48.0));
                    if ui.add_enabled(!self.is_scanning, power_btn).clicked() {
                        self.toggle_zapret();
                    }
                });
            });
        });

        ui.add_space(12.0);

        // Quick Actions Row
        ui.columns(2, |cols| {
            Self::card_frame().show(&mut cols[0], |ui| {
                ui.label(RichText::new("Поиск самого быстрого пути").size(15.0).strong());
                ui.add_space(4.0);
                ui.label(
                    RichText::new("Переберёт все general*.bat, замерит пинг до Discord / YouTube и сам включит лучший.")
                        .size(12.0)
                        .color(Color32::from_rgb(148, 163, 184)),
                );
                ui.add_space(10.0);
                let scan_btn = egui::Button::new(
                    RichText::new(if self.is_scanning {
                        "⏳ Идёт сканирование..."
                    } else {
                        "⚡ Скан самых быстрых путей"
                    })
                    .strong()
                    .color(Color32::WHITE),
                )
                .fill(Color32::from_rgb(99, 102, 241))
                .min_size(Vec2::new(ui.available_width(), 38.0));
                if ui.add_enabled(!self.is_scanning, scan_btn).clicked() {
                    self.start_scan();
                }
            });

            Self::card_frame().show(&mut cols[1], |ui| {
                ui.label(RichText::new("Быстрая диагностика").size(15.0).strong());
                ui.add_space(4.0);
                ui.label(
                    RichText::new("Проверит доступность Discord, YouTube и Cloudflare на текущей конфигурации.")
                        .size(12.0)
                        .color(Color32::from_rgb(148, 163, 184)),
                );
                ui.add_space(10.0);
                let ping_btn = egui::Button::new(RichText::new(if self.is_pinging {
                    "Проверка..."
                } else {
                    "📡 Проверить текущий пинг"
                }))
                .min_size(Vec2::new(ui.available_width(), 38.0));
                if ui.add_enabled(!self.is_pinging && !self.is_scanning, ping_btn).clicked() {
                    self.start_quick_ping();
                }

                if !self.last_ping_details.is_empty() {
                    ui.add_space(8.0);
                    ui.horizontal_wrapped(|ui| {
                        for (name, ms) in &self.last_ping_details {
                            let (txt, col) = match ms {
                                Some(v) => (
                                    format!("✓ {name}: {v:.0} ms"),
                                    Color32::from_rgb(16, 185, 129),
                                ),
                                None => (
                                    format!("✗ {name}"),
                                    Color32::from_rgb(239, 68, 68),
                                ),
                            };
                            ui.label(RichText::new(txt).size(11.5).color(col));
                        }
                    });
                }
            });
        });

        ui.add_space(12.0);

        // Quick Toggles Card
        Self::card_frame().show(ui, |ui| {
            ui.label(RichText::new("Быстрые переключатели").size(15.0).strong());
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label("Game Filter:");
                for mode in [
                    GameFilterMode::Disabled,
                    GameFilterMode::All,
                    GameFilterMode::Tcp,
                    GameFilterMode::Udp,
                ] {
                    if ui.selectable_label(self.game_filter == mode, mode.label()).clicked() {
                        self.game_filter = mode;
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
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label("IPSet фильтр:");
                for mode in [IpsetMode::Loaded, IpsetMode::None, IpsetMode::Any] {
                    if ui.selectable_label(self.ipset_mode == mode, mode.label()).clicked() {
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
    }

    fn draw_strategies(&mut self, ui: &mut egui::Ui) {
        Self::card_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Стратегии (general*.bat)").size(16.0).strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if self.is_scanning {
                        let stop_btn = egui::Button::new(
                            RichText::new("⏹ Остановить скан").color(Color32::WHITE).strong(),
                        )
                        .fill(Color32::from_rgb(239, 68, 68));
                        if ui.add(stop_btn).clicked() {
                            self.stop_scan();
                        }
                    } else {
                        let scan_btn = egui::Button::new(
                            RichText::new("⚡ Скан самых быстрых путей")
                                .color(Color32::WHITE)
                                .strong(),
                        )
                        .fill(Color32::from_rgb(99, 102, 241));
                        if ui.add(scan_btn).clicked() {
                            self.start_scan();
                        }
                    }
                });
            });

            if self.is_scanning {
                ui.add_space(8.0);
                let (cur, tot) = self.scan_progress;
                let frac = if tot > 0 { cur as f32 / tot as f32 } else { 0.0 };
                ui.add(
                    egui::ProgressBar::new(frac)
                        .text(format!("Проверка {cur}/{tot}: {}", self.scan_current_name)),
                );
            }
        });

        ui.add_space(10.0);

        let mut to_apply: Option<String> = None;
        Self::card_frame().show(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                egui::Grid::new("strategies_grid")
                    .num_columns(5)
                    .spacing([14.0, 8.0])
                    .striped(true)
                    .show(ui, |ui| {
                        ui.label(RichText::new("Стратегия").strong());
                        ui.label(RichText::new("Статус").strong());
                        ui.label(RichText::new("Успешно").strong());
                        ui.label(RichText::new("Пинг").strong());
                        ui.label(RichText::new("Действие").strong());
                        ui.end_row();

                        for (idx, item) in self.strategies.iter().enumerate() {
                            let is_active = self.running && self.active_strategy == item.name;
                            let title = if idx == 0 && item.passed > 0 {
                                format!("🏆 {}", item.name)
                            } else {
                                item.name.clone()
                            };
                            ui.label(RichText::new(title).color(if is_active {
                                Color32::from_rgb(52, 211, 153)
                            } else {
                                Color32::from_rgb(248, 250, 252)
                            }));

                            let (st_txt, st_col) = match item.status {
                                StrategyStatus::Pending => ("Не проверено", Color32::from_rgb(148, 163, 184)),
                                StrategyStatus::Testing => ("⏳ Тест...", Color32::from_rgb(129, 140, 248)),
                                StrategyStatus::Ok => ("✅ Работает", Color32::from_rgb(16, 185, 129)),
                                StrategyStatus::Partial => ("⚠ Частично", Color32::from_rgb(245, 158, 11)),
                                StrategyStatus::Failed => ("❌ Не отвечает", Color32::from_rgb(239, 68, 68)),
                                StrategyStatus::Error => ("❌ Ошибка", Color32::from_rgb(239, 68, 68)),
                            };
                            let st_lbl = ui.label(RichText::new(st_txt).color(st_col));
                            if !item.error_msg.is_empty() {
                                st_lbl.on_hover_text(&item.error_msg);
                            }

                            let avail = if item.total > 0 {
                                format!("{}/{}", item.passed, item.total)
                            } else {
                                "—".into()
                            };
                            ui.label(avail);

                            let ping_txt = item
                                .avg_ping_ms
                                .map(|ms| format!("{ms:.0} ms"))
                                .unwrap_or_else(|| "—".into());
                            ui.label(ping_txt);

                            if ui
                                .add_enabled(
                                    !self.is_scanning,
                                    egui::Button::new(if is_active { "Активна" } else { "Включить" }),
                                )
                                .clicked()
                            {
                                to_apply = Some(item.name.clone());
                            }
                            ui.end_row();
                        }
                    });
            });
        });

        if let Some(name) = to_apply {
            self.apply_strategy(&name);
        }
    }

    fn draw_settings(&mut self, ui: &mut egui::Ui) {
        Self::card_frame().show(ui, |ui| {
            ui.label(RichText::new("Папка zapret-discord-youtube").size(15.0).strong());
            ui.add_space(4.0);
            let path_str = self
                .zapret_dir
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "Не найдена".into());
            ui.horizontal(|ui| {
                ui.label(RichText::new(path_str).color(Color32::from_rgb(148, 163, 184)));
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
                    "⬇ Скачивание..."
                } else {
                    "⬇ Скачать / Обновить zapret с GitHub"
                });
                if ui.add_enabled(!self.is_downloading && !self.is_scanning, dl_btn).clicked() {
                    self.start_download_zapret();
                }
            });
        });

        ui.add_space(10.0);

        Self::card_frame().show(ui, |ui| {
            ui.label(RichText::new("IPSet и обновления").size(15.0).strong());
            ui.add_space(6.0);
            if ui.button("↻ Обновить ipset-all.txt с GitHub").clicked() {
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

        ui.add_space(10.0);

        Self::card_frame().show(ui, |ui| {
            ui.label(
                RichText::new("Обновление Zapret Control (GitHub)")
                    .size(15.0)
                    .strong(),
            );
            ui.add_space(4.0);
            ui.label(
                RichText::new(&self.update_status_text)
                    .size(12.5)
                    .color(if self.available_update.is_some() {
                        Color32::from_rgb(52, 211, 153)
                    } else {
                        Color32::from_rgb(148, 163, 184)
                    }),
            );
            ui.add_space(8.0);
            let mut do_check = false;
            let mut do_update = false;
            let avail_info = self.available_update.clone();
            ui.horizontal(|ui| {
                let chk_btn = egui::Button::new(if self.is_checking_update {
                    "⏳ Проверка..."
                } else {
                    "↻ Проверить обновления"
                });
                if ui
                    .add_enabled(!self.is_checking_update && !self.is_updating_app, chk_btn)
                    .clicked()
                {
                    do_check = true;
                }
                if let Some(ref info) = avail_info {
                    let upd_btn = egui::Button::new(
                        RichText::new(if self.is_updating_app {
                            "⏳ Установка..."
                        } else {
                            "⬇ Установить обновление и перезапустить"
                        })
                        .strong()
                        .color(Color32::from_rgb(2, 44, 34)),
                    )
                    .fill(Color32::from_rgb(52, 211, 153));
                    if ui
                        .add_enabled(!self.is_updating_app && !self.is_scanning, upd_btn)
                        .clicked()
                    {
                        do_update = true;
                    }
                    ui.hyperlink_to("Открыть на GitHub", &info.html_url);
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
            ui.label(RichText::new("Поведение приложения").size(15.0).strong());
            ui.add_space(6.0);
            if ui.checkbox(&mut self.autostart, "Автозапуск программы с Windows").changed() {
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
                    "Автоматически включать Запрет при запуске",
                )
                .changed()
            {
                self.config.save();
            }
            if ui
                .checkbox(&mut self.config.minimize_to_tray, "Сворачивать в трей при закрытии")
                .changed()
            {
                self.config.save();
            }
        });
    }

    fn draw_logs(&mut self, ui: &mut egui::Ui) {
        Self::card_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Журнал событий").size(15.0).strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Очистить").clicked() {
                        self.logs.clear();
                    }
                });
            });
            ui.add_space(8.0);
            egui::ScrollArea::vertical()
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    for line in &self.logs {
                        ui.label(RichText::new(line).monospace().size(12.0));
                    }
                });
        });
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
                let _ = stop_zapret();
            }
        }

        egui::SidePanel::left("sidebar")
            .resizable(false)
            .exact_width(205.0)
            .frame(
                egui::Frame::none()
                    .fill(Color32::from_rgb(15, 23, 42))
                    .stroke(Stroke::new(1.0_f32, Color32::from_rgb(30, 41, 59)))
                    .inner_margin(egui::Margin::same(12.0)),
            )
            .show(ctx, |ui| {
                self.draw_sidebar(ui);
            });

        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(Color32::from_rgb(11, 15, 23))
                    .inner_margin(egui::Margin::same(16.0)),
            )
            .show(ctx, |ui| match self.tab {
                Tab::Dashboard => self.draw_dashboard(ui),
                Tab::Strategies => self.draw_strategies(ui),
                Tab::Settings => self.draw_settings(ui),
                Tab::Logs => self.draw_logs(ui),
            });

        if self.is_scanning
            || self.is_pinging
            || self.is_downloading
            || self.is_checking_update
            || self.is_updating_app
        {
            ctx.request_repaint_after(Duration::from_millis(100));
        } else {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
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
    let start_minimized = std::env::args().any(|a| a == "--minimized");
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([920.0, 620.0])
        .with_min_inner_size([780.0, 520.0])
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
