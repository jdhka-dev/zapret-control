use super::*;

impl ZapretApp {
    pub(super) fn draw_strategies(&mut self, ui: &mut Ui) {
        let (accent, light) = appearance::palette(self.config.accent);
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
                        .fill(accent)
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
                        .fill(accent)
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
                                appearance::tint(accent, (20.0 + pulse * 20.0) as u8),
                                lerp_color(accent, light, pulse),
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
                                                        light
                                                    } else {
                                                        TEXT_PRIMARY
                                                    }),
                                            );
                                        },
                                    );

                                    let (st_txt, st_col) = match item.status {
                                        StrategyStatus::Pending => ("Не проверено", TEXT_MUTED),
                                        StrategyStatus::Testing => ("Тест...", light),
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
                                                        light,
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
}
