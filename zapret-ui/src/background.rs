use super::*;

impl ZapretApp {
    pub(super) fn start_scan(&mut self) {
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

    pub(super) fn stop_scan(&mut self) {
        self.scan_cancel.store(true, Ordering::Relaxed);
        self.log("⏹ Остановка сканирования...");
    }

    pub(super) fn start_quick_ping(&mut self) {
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

    pub(super) fn start_download_zapret(&mut self) {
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

    pub(super) fn start_check_app_update(&mut self, silent: bool) {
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

    pub(super) fn start_apply_app_update(&mut self) {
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

    pub(super) fn poll_background(&mut self, ctx: &egui::Context) {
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

                    self.notify(if cancelled { "Сканирование отменено" } else { "Сканирование завершено" });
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
                        self.notify("Ни одна стратегия не прошла проверку");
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
                    self.notify(&format!("Проверка связи: {}", self.last_ping_summary));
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
}
