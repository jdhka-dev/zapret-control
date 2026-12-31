use super::*;

impl ZapretApp {
    pub(super) fn draw_power_button(&self, ui: &mut Ui) -> egui::Response {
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
            egui::FontId::proportional(if self.running { 12.0 } else { 13.0 }),
            text_col,
        );

        resp
    }

    pub(super) fn draw_dashboard(&mut self, ui: &mut Ui) {
        egui::ScrollArea::vertical()
            .id_salt("dashboard_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                self.draw_dashboard_content(ui);
            });
    }

    pub(super) fn draw_dashboard_content(&mut self, ui: &mut Ui) {
        let (accent, light) = appearance::palette(self.config.accent);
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
                .fill(appearance::tint(accent, 22))
                .stroke(Stroke::new(1.0_f32, accent))
                .rounding(Rounding::same(12.0))
                .inner_margin(Margin::symmetric(16.0, 10.0))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new("Идёт скачивание zapret-discord-youtube с GitHub...")
                            .strong()
                            .color(light),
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
                            badge_pill(ui, engine, light, BG_CARD_ALT, BORDER_SUBTLE);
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
                .fill(accent)
                .stroke(Stroke::new(1.0_f32, light))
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
                        draw_spinner(ui.painter(), sp_rect.center(), 6.5, time, light);
                        ui.label(
                            RichText::new("Измеряю отклик Discord, YouTube и Cloudflare...")
                                .size(12.5)
                                .color(light),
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
                    p.rect_filled(pill, 2.5, light);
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
                        accent
                    })
                    .stroke(Stroke::new(
                        1.0_f32,
                        if rust_ready { ACCENT_EMERALD } else { accent },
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
                            accent,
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
                            accent,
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
}
