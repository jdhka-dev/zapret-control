use super::*;

impl ZapretApp {
    pub(super) fn draw_settings(&mut self, ui: &mut Ui) {
        let (accent, light) = appearance::palette(self.config.accent);
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                self.draw_appearance(ui);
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
                            badge_pill(ui, engine, light, BG_CARD_ALT, BORDER_SUBTLE);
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
                    if appearance::toggle(ui, &mut self.autostart, "Автозапуск программы с Windows (в трее)", accent)
                    {
                        match set_autostart(self.autostart) {
                            Ok(msg) => self.log(msg),
                            Err(err) => {
                                self.log(format!("❌ {err}"));
                                self.autostart = is_autostart_enabled();
                            }
                        }
                    }
                    if appearance::toggle(ui, &mut self.config.auto_start_zapret, "Автоматически включать Запрет при запуске программы", accent)
                    {
                        self.config.save();
                    }
                    if appearance::toggle(ui, &mut self.config.minimize_to_tray, "Сворачивать в трей при закрытии окна", accent)
                    {
                        self.config.save();
                    }
                    if appearance::toggle(ui, &mut self.config.watchdog_enabled, "Авто-переключение при отвале (Watchdog, проверка каждые 30 сек)", accent)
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
                        .fill(accent)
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
}
