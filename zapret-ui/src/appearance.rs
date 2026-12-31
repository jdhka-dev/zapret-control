use super::*;

pub(super) const FULL_SIZE: Vec2 = Vec2::new(980.0, 690.0);

pub(super) fn dimensions(compact: bool) -> (Vec2, Vec2) {
    if compact {
        (Vec2::new(390.0, 254.0), Vec2::new(370.0, 248.0))
    } else {
        (FULL_SIZE, Vec2::new(900.0, 620.0))
    }
}

const COLORS: [(&str, Color32); 6] = [
    ("Индиго", Color32::from_rgb(89, 84, 214)),
    ("Синий", Color32::from_rgb(33, 99, 202)),
    ("Бирюзовый", Color32::from_rgb(10, 118, 116)),
    ("Фиолетовый", Color32::from_rgb(136, 62, 200)),
    ("Розовый", Color32::from_rgb(188, 50, 117)),
    ("Оранжевый", Color32::from_rgb(186, 76, 17)),
];

pub(super) fn palette(index: usize) -> (Color32, Color32) {
    let color = COLORS.get(index).unwrap_or(&COLORS[0]).1;
    (color, lerp_color(color, Color32::WHITE, 0.46))
}

pub(super) fn tint(c: Color32, alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), alpha)
}

pub(super) fn toggle(ui: &mut Ui, value: &mut bool, label: &str, accent: Color32) -> bool {
    ui.horizontal(|ui| {
        let (rect, response) = ui.allocate_exact_size(Vec2::new(40.0, 22.0), Sense::click());
        let caption = ui.add(egui::Label::new(label).sense(Sense::click()));
        let changed = response.clicked() || caption.clicked();
        if changed {
            *value = !*value;
        }
        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), *value, label)
        });
        let t = ui.ctx().animate_bool_with_time(response.id, *value, 0.18);
        let edge = if response.has_focus() {
            Stroke::new(1.0_f32, Color32::WHITE)
        } else {
            Stroke::NONE
        };
        ui.painter()
            .rect(rect, 11.0, lerp_color(BORDER_BRIGHT, accent, t), edge);
        ui.painter().circle_filled(
            Pos2::new(rect.left() + 11.0 + 18.0 * t, rect.center().y),
            7.5,
            Color32::WHITE,
        );
        changed
    })
    .inner
}

impl ZapretApp {
    pub(super) fn switch_size(&mut self, ctx: &egui::Context) {
        use egui::ViewportCommand as Cmd;
        let compact = !self.config.compact;
        let (size, minimum) = dimensions(compact);
        if compact {
            self.was_maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
            if !self.was_maximized {
                self.full_size = ctx.screen_rect().size();
            }
            ctx.send_viewport_cmd(Cmd::Maximized(false));
        }
        ctx.send_viewport_cmd(Cmd::MinInnerSize(minimum));
        ctx.send_viewport_cmd(Cmd::InnerSize(if compact {
            size
        } else {
            self.full_size.max(minimum)
        }));
        if !compact && self.was_maximized {
            ctx.send_viewport_cmd(Cmd::Maximized(true));
        }
        self.config.compact = compact;
        self.config.save();
        self.tab_anim_start = Instant::now();
        ctx.request_repaint();
    }

    pub(super) fn draw_appearance(&mut self, ui: &mut Ui) {
        Self::card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new("Оформление и уведомления")
                    .strong()
                    .size(15.5),
            );
            ui.horizontal_wrapped(|ui| {
                ui.label("Акцент");
                for (i, (name, color)) in COLORS.iter().enumerate() {
                    let selected = self.config.accent == i;
                    let (rect, response) =
                        ui.allocate_exact_size(Vec2::splat(32.0), Sense::click());
                    let t = ui.ctx().animate_bool_with_time(
                        response.id,
                        selected || response.hovered(),
                        0.16,
                    );
                    ui.painter()
                        .circle_filled(rect.center(), 11.0 + 2.0 * t, *color);
                    if selected {
                        ui.painter().circle_stroke(
                            rect.center(),
                            15.0,
                            Stroke::new(1.5_f32, palette(i).1),
                        );
                        ui.painter()
                            .circle_filled(rect.center(), 3.5, Color32::WHITE);
                    }
                    if response.on_hover_text(*name).clicked() && !selected {
                        self.config.accent = i;
                        Self::configure_style(ui.ctx(), i);
                        self.config.save();
                    }
                }
                ui.label(
                    RichText::new(COLORS.get(self.config.accent).unwrap_or(&COLORS[0]).0)
                        .color(palette(self.config.accent).1),
                );
            });
            ui.horizontal_wrapped(|ui| {
                if toggle(
                    ui,
                    &mut self.config.notifications,
                    "Уведомления Windows",
                    palette(self.config.accent).0,
                ) {
                    self.config.save();
                }
                if ui
                    .add_enabled(self.config.notifications, egui::Button::new("Проверить"))
                    .clicked()
                {
                    self.notify(notifications::TEST_MESSAGE);
                }
            });
        });
    }

    pub(super) fn draw_compact(&mut self, ctx: &egui::Context) {
        let (accent, light) = palette(self.config.accent);
        egui::CentralPanel::default()
            .frame(Frame::none().fill(BG_CANVAS).inner_margin(16.0))
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = 7.0;
                ui.set_opacity(
                    0.45 + 0.55
                        * ease_out_cubic(
                            (self.tab_anim_start.elapsed().as_secs_f32() / 0.22).min(1.0),
                        ),
                );
                ui.horizontal(|ui| {
                    if let Some(logo) = &self.logo_tex {
                        ui.image((logo.id(), Vec2::splat(26.0)));
                    }
                    ui.label(RichText::new("Zapret Control").strong().size(16.0));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("Полное окно").clicked() {
                            self.switch_size(ctx);
                        }
                    });
                });
                Self::card_frame()
                    .inner_margin(Margin::symmetric(14.0, 10.0))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let (status, color) = if self.is_scanning {
                            ("Сканирование", light)
                        } else if self.is_downloading {
                            ("Загрузка", light)
                        } else if self.running {
                            ("Включён", ACCENT_EMERALD_LT)
                        } else {
                            ("Выключен", TEXT_SECONDARY)
                        };
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(status).strong().color(color));
                            ui.add(
                                egui::Label::new(RichText::new(&self.active_strategy).color(light))
                                    .truncate(),
                            );
                        });
                        ui.label(
                            RichText::new(&self.last_ping_summary)
                                .size(12.5)
                                .color(TEXT_SECONDARY),
                        );
                    });
                ui.horizontal(|ui| {
                    if self.draw_power_button(ui).clicked() {
                        self.toggle_zapret();
                    }
                    let button = egui::Button::new(
                        RichText::new(if self.is_pinging {
                            "Проверка…"
                        } else {
                            "Пинг"
                        })
                        .color(Color32::WHITE),
                    )
                    .fill(accent)
                    .min_size(Vec2::new(ui.available_width(), 54.0));
                    if ui
                        .add_enabled(!self.is_pinging && !self.is_scanning, button)
                        .clicked()
                    {
                        self.start_quick_ping();
                    }
                });
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn old_settings_and_new_preferences() {
        let mut cfg: AppConfig = serde_json::from_str(r#"{"last_strategy":"test.bat"}"#).unwrap();
        assert!(!cfg.compact && cfg.notifications && cfg.accent == 0);
        cfg.compact = true;
        cfg.notifications = false;
        cfg.accent = 4;
        let copy: AppConfig = serde_json::from_str(&serde_json::to_string(&cfg).unwrap()).unwrap();
        assert!(copy.compact && !copy.notifications && copy.accent == 4);
        assert_eq!(copy.last_strategy, "test.bat");
        assert_eq!(palette(usize::MAX), palette(0));
    }
}
