use super::*;
use std::os::windows::process::CommandExt;
use std::sync::OnceLock;
use windows::core::HSTRING;
use windows::Data::Xml::Dom::XmlDocument;
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};

pub(super) const TEST_MESSAGE: &str = "Пробное уведомление Zapret Control";
const APP_ID: &str = "jdhka.ZapretControl";

fn toast_xml(message: &str) -> String {
    let body = message
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    format!(
        r#"<toast duration="short"><visual><binding template="ToastGeneric"><text>Zapret Control</text><text>{body}</text></binding></visual></toast>"#
    )
}

fn show_windows(message: &str) -> Result<(), Box<dyn std::error::Error>> {
    // Unpackaged desktop applications need a registered AppUserModelID.
    static REGISTERED: OnceLock<bool> = OnceLock::new();
    if !*REGISTERED.get_or_init(|| {
        std::process::Command::new("reg.exe")
            .args([
                "add",
                &format!(r"HKCU\Software\Classes\AppUserModelId\{APP_ID}"),
                "/v",
                "DisplayName",
                "/t",
                "REG_SZ",
                "/d",
                "Zapret Control",
                "/f",
            ])
            .creation_flags(backend::CREATE_NO_WINDOW)
            .output()
            .is_ok_and(|out| out.status.success())
    }) {
        return Err("Не удалось зарегистрировать уведомления Windows".into());
    }
    let xml = XmlDocument::new()?;
    xml.LoadXml(&HSTRING::from(toast_xml(message)))?;
    let toast = ToastNotification::CreateToastNotification(&xml)?;
    toast.SetTag(&HSTRING::from("status"))?;
    let notifier = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP_ID))?;
    if notifier.Setting()? != windows::UI::Notifications::NotificationSetting::Enabled {
        return Err("Проверьте разрешение на уведомления в параметрах Windows".into());
    }
    notifier.Show(&toast)?;
    Ok(())
}

impl ZapretApp {
    pub(super) fn notify(&mut self, message: &str) {
        self.pending_notice = Some(message.to_owned());
    }

    pub(super) fn draw_notice(&mut self, ctx: &egui::Context) {
        if let Some((rx, test)) = self.notification_result.take() {
            match rx.try_recv() {
                Ok(error) => {
                    self.log(format!("Уведомления Windows: {error}"));
                    if test {
                        self.notice = Some((
                            "Уведомление Windows недоступно. См. журнал".into(),
                            Instant::now(),
                        ));
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    self.notification_result = Some((rx, test))
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {}
            }
        }
        // Coalesce overlapping events such as a scan finishing and a strategy starting.
        if let Some(message) = self.pending_notice.take() {
            if self.config.notifications {
                let body = message.clone();
                let (tx, rx) = channel();
                self.notification_result = Some((rx, message == TEST_MESSAGE));
                std::thread::spawn(move || {
                    if let Err(err) = show_windows(&body) {
                        let _ = tx.send(err.to_string());
                    }
                });
            }
            self.notice = Some((message, Instant::now()));
        }
        let Some((message, started)) = &self.notice else {
            return;
        };
        let age = started.elapsed().as_secs_f32();
        if age >= 3.5 {
            self.notice = None;
            return;
        }
        let t = ease_out_cubic((age / 0.22).min((3.5 - age) / 0.28).clamp(0.0, 1.0));
        egui::Area::new(Id::new("notice"))
            .order(egui::Order::Foreground)
            .interactable(false)
            .anchor(egui::Align2::CENTER_BOTTOM, [0.0, -8.0 + 14.0 * (1.0 - t)])
            .show(ctx, |ui| {
                ui.set_opacity(t);
                let (accent, light) = appearance::palette(self.config.accent);
                Frame::none()
                    .fill(BG_CARD_ALT)
                    .stroke(Stroke::new(1.0_f32, accent))
                    .inner_margin(Margin::symmetric(12.0, 6.0))
                    .rounding(10.0)
                    .show(ui, |ui| {
                        ui.set_max_width((ctx.screen_rect().width() - 56.0).min(460.0));
                        ui.label(RichText::new(message).color(light).size(12.0));
                    });
            });
        ctx.request_repaint_after(Duration::from_millis(if t < 1.0 { 16 } else { 150 }));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn escape_notification_content() {
        assert!(super::toast_xml("A&B <test>").contains("A&amp;B &lt;test&gt;"));
    }
}
