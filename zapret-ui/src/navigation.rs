use super::*;

impl ZapretApp {
    // ------------------------------------------------------------------
    // UI Helpers
    // ------------------------------------------------------------------
    pub(super) fn card_frame() -> Frame {
        Frame::none()
            .fill(BG_CARD)
            .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
            .rounding(Rounding::same(14.0))
            .inner_margin(Margin::same(18.0))
    }

    pub(super) fn draw_nav_item(
        &mut self,
        ui: &mut Ui,
        target: Tab,
        label: &str,
        count_badge: Option<usize>,
        draw_bg: bool,
    ) {
        let (_, light) = appearance::palette(self.config.accent);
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
            if selected { light } else { fg },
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
                    appearance::tint(light, 50)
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

    pub(super) fn draw_sidebar(&mut self, ui: &mut Ui) {
        let (accent, light) = appearance::palette(self.config.accent);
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
                                .color(light),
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
                    light,
                    appearance::tint(accent, 26),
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
                            draw_spinner(p, dot_rect.center(), 6.0, time, light);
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
                    appearance::tint(accent, 36),
                    Stroke::new(1.0_f32, appearance::tint(light, 125)),
                );
                let bar = Rect::from_min_size(
                    Pos2::new(glider_rect.left() + 3.0, glider_rect.top() + 8.0),
                    Vec2::new(3.0, glider_rect.height() - 16.0),
                );
                p.rect_filled(bar, 2.0, light);

                self.draw_nav_item(ui, Tab::Dashboard, "Главная", None, true);
                self.draw_nav_item(ui, Tab::Strategies, "Стратегии", Some(self.strategies.len()), true);
                self.draw_nav_item(ui, Tab::Settings, "Настройки", None, true);
                self.draw_nav_item(ui, Tab::Logs, "Журнал", Some(self.logs.len()), true);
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
                if ui.add_sized([ui.available_width(), 32.0], egui::Button::new("Компактный режим")).clicked() {
                    self.switch_size(ui.ctx());
                }
            });
            if trigger_update {
                self.start_apply_app_update();
            } else if trigger_check {
                self.start_check_app_update(false);
            }
        });
    }
}
