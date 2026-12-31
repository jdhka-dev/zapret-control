use super::*;

impl ZapretApp {
    pub(super) fn draw_logs(&mut self, ui: &mut Ui) {
        let (_, light) = appearance::palette(self.config.accent);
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
                                    light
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
