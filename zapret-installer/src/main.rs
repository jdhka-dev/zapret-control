#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::fs;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::Duration;

use eframe::egui::{self, Color32, RichText, Rounding, Stroke, Vec2};

const CREATE_NO_WINDOW: u32 = 0x08000000;
const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
const UNINSTALL_REG_KEY: &str = r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\ZapretControl";
const TASK_NAME: &str = "ZapretControlRust";

static EMBEDDED_APP_EXE: &[u8] = include_bytes!("../../zapret-ui/target/release/zapret-control.exe");
static EMBEDDED_ICO: &[u8] = include_bytes!("../../zapret-ui/assets/zapret.ico");
static EMBEDDED_PNG: &[u8] = include_bytes!("../../zapret-ui/assets/zapret.png");
static EMBEDDED_README: &[u8] = include_bytes!("../../README.md");
static EMBEDDED_LICENSE: &[u8] = include_bytes!("../../LICENSE");
static EMBEDDED_NOTICES: &[u8] = include_bytes!("../../THIRD_PARTY_NOTICES.md");
static EMBEDDED_SECURITY: &[u8] = include_bytes!("../../SECURITY.md");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Options,
    Working,
    Done,
    Failed,
}

enum WorkerEvent {
    Progress(f32, String),
    Finished(Result<PathBuf, String>),
}

#[derive(Clone)]
struct InstallConfig {
    install_dir: PathBuf,
    desktop_shortcut: bool,
    start_menu_shortcut: bool,
    autostart: bool,
}

fn default_install_dir() -> PathBuf {
    let pf = std::env::var_os("ProgramFiles")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Program Files"));
    pf.join("Zapret Control")
}

fn stop_running_processes() {
    for proc_name in ["zapret-control.exe", "winws.exe", "winws2.exe"] {
        let _ = Command::new("taskkill")
            .args(["/F", "/T", "/IM", proc_name])
            .creation_flags(CREATE_NO_WINDOW)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    for svc in ["zapret", "WinDivert", "WinDivert14"] {
        let _ = Command::new("sc")
            .args(["stop", svc])
            .creation_flags(CREATE_NO_WINDOW)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    std::thread::sleep(Duration::from_millis(300));
}

fn create_shortcut(
    link_path: &Path,
    target_exe: &Path,
    working_dir: &Path,
    icon_path: &Path,
    args: &str,
    description: &str,
) -> Result<(), String> {
    if let Some(parent) = link_path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let script = "\
$sh = New-Object -ComObject WScript.Shell; \
$sc = $sh.CreateShortcut($env:ZC_LNK); \
$sc.TargetPath = $env:ZC_TGT; \
$sc.WorkingDirectory = $env:ZC_WD; \
$sc.IconLocation = $env:ZC_ICO; \
$sc.Arguments = $env:ZC_ARG; \
$sc.Description = $env:ZC_DSC; \
$sc.Save()";

    let out = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .env("ZC_LNK", link_path)
        .env("ZC_TGT", target_exe)
        .env("ZC_WD", working_dir)
        .env("ZC_ICO", icon_path)
        .env("ZC_ARG", args)
        .env("ZC_DSC", description)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("Ошибка PowerShell при создании ярлыка: {e}"))?;

    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

fn reg_add_sz(name: &str, value: &str) -> Result<(), String> {
    let out = Command::new("reg")
        .args(["add", UNINSTALL_REG_KEY, "/v", name, "/t", "REG_SZ", "/d", value, "/f"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

fn reg_add_dword(name: &str, value: u32) -> Result<(), String> {
    let v = value.to_string();
    let out = Command::new("reg")
        .args(["add", UNINSTALL_REG_KEY, "/v", name, "/t", "REG_DWORD", "/d", &v, "/f"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

fn desktop_link_path() -> Option<PathBuf> {
    std::env::var_os("PUBLIC")
        .map(PathBuf::from)
        .map(|p| p.join("Desktop").join("Zapret Control.lnk"))
        .or_else(|| {
            std::env::var_os("USERPROFILE")
                .map(PathBuf::from)
                .map(|p| p.join("Desktop").join("Zapret Control.lnk"))
        })
}

fn start_menu_dir() -> Option<PathBuf> {
    std::env::var_os("ProgramData")
        .map(PathBuf::from)
        .map(|p| {
            p.join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs")
                .join("Zapret Control")
        })
}

fn perform_install(cfg: &InstallConfig, report: &dyn Fn(f32, &str)) -> Result<PathBuf, String> {
    report(0.10, "Остановка запущенных процессов Zapret Control / winws...");
    stop_running_processes();

    report(0.25, "Создание папки установки...");
    fs::create_dir_all(&cfg.install_dir)
        .map_err(|e| format!("Не удалось создать папку {}: {e}", cfg.install_dir.display()))?;

    let app_exe = cfg.install_dir.join("zapret-control.exe");
    let ico_path = cfg.install_dir.join("zapret.ico");
    let uninst_exe = cfg.install_dir.join("uninstall.exe");

    report(0.45, "Распаковка zapret-control.exe и ресурсов...");
    fs::write(&app_exe, EMBEDDED_APP_EXE)
        .map_err(|e| format!("Не удалось записать zapret-control.exe: {e}"))?;
    fs::write(&ico_path, EMBEDDED_ICO)
        .map_err(|e| format!("Не удалось записать zapret.ico: {e}"))?;
    fs::write(cfg.install_dir.join("README.md"), EMBEDDED_README).ok();
    fs::write(cfg.install_dir.join("LICENSE"), EMBEDDED_LICENSE).ok();
    fs::write(cfg.install_dir.join("THIRD_PARTY_NOTICES.md"), EMBEDDED_NOTICES).ok();
    fs::write(cfg.install_dir.join("SECURITY.md"), EMBEDDED_SECURITY).ok();

    if let Ok(self_exe) = std::env::current_exe() {
        if self_exe != uninst_exe {
            let _ = fs::copy(&self_exe, &uninst_exe);
        }
    }

    report(0.65, "Создание ярлыков...");
    if cfg.desktop_shortcut {
        if let Some(lnk) = desktop_link_path() {
            create_shortcut(
                &lnk,
                &app_exe,
                &cfg.install_dir,
                &ico_path,
                "",
                "Zapret Control — GUI для обхода DPI",
            )?;
        }
    }
    if cfg.start_menu_shortcut {
        if let Some(sm) = start_menu_dir() {
            create_shortcut(
                &sm.join("Zapret Control.lnk"),
                &app_exe,
                &cfg.install_dir,
                &ico_path,
                "",
                "Zapret Control — GUI для обхода DPI",
            )?;
            if uninst_exe.is_file() {
                create_shortcut(
                    &sm.join("Удалить Zapret Control.lnk"),
                    &uninst_exe,
                    &cfg.install_dir,
                    &ico_path,
                    "--uninstall",
                    "Удалить Zapret Control",
                )?;
            }
        }
    }

    report(0.80, "Регистрация в Windows (Программы и компоненты)...");
    let size_kb = (EMBEDDED_APP_EXE.len() / 1024).max(1024) as u32;
    let uninst_cmd = format!("\"{}\" --uninstall", uninst_exe.display());
    reg_add_sz("DisplayName", "Zapret Control")?;
    reg_add_sz("DisplayVersion", APP_VERSION)?;
    reg_add_sz("Publisher", "jdhka-dev")?;
    reg_add_sz("InstallLocation", &cfg.install_dir.display().to_string())?;
    reg_add_sz("DisplayIcon", &ico_path.display().to_string())?;
    reg_add_sz("UninstallString", &uninst_cmd)?;
    reg_add_sz("URLInfoAbout", "https://github.com/jdhka-dev/zapret-control")?;
    reg_add_dword("EstimatedSize", size_kb)?;
    reg_add_dword("NoModify", 1)?;
    reg_add_dword("NoRepair", 1)?;

    if cfg.autostart {
        report(0.92, "Настройка автозапуска с Windows...");
        let tr = format!("\"{}\" --minimized", app_exe.display());
        let _ = Command::new("schtasks")
            .args(["/create", "/tn", TASK_NAME, "/tr", &tr, "/sc", "onlogon", "/rl", "highest", "/f"])
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }

    report(1.0, "Установка успешно завершена!");
    Ok(app_exe)
}

fn find_installed_dir() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            if dir.join("zapret-control.exe").is_file() {
                return dir.to_path_buf();
            }
        }
    }
    default_install_dir()
}

fn perform_uninstall(
    install_dir: &Path,
    remove_data: bool,
    report: &dyn Fn(f32, &str),
) -> Result<PathBuf, String> {
    report(0.15, "Остановка Zapret Control и драйвера WinDivert...");
    stop_running_processes();

    report(0.35, "Удаление задачи автозапуска...");
    let _ = Command::new("schtasks")
        .args(["/delete", "/tn", TASK_NAME, "/f"])
        .creation_flags(CREATE_NO_WINDOW)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();

    report(0.55, "Удаление ярлыков...");
    if let Some(lnk) = desktop_link_path() {
        let _ = fs::remove_file(lnk);
    }
    if let Some(sm) = start_menu_dir() {
        let _ = fs::remove_dir_all(sm);
    }

    report(0.75, "Удаление записи из реестра Windows...");
    let _ = Command::new("reg")
        .args(["delete", UNINSTALL_REG_KEY, "/f"])
        .creation_flags(CREATE_NO_WINDOW)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();

    report(0.90, "Удаление файлов программы...");
    for fname in [
        "zapret-control.exe",
        "zapret-control.exe.old",
        "zapret-control.exe.new",
        "zapret.ico",
        "README.md",
        "LICENSE",
        "THIRD_PARTY_NOTICES.md",
        "SECURITY.md",
    ] {
        let _ = fs::remove_file(install_dir.join(fname));
    }

    if remove_data {
        let _ = fs::remove_file(install_dir.join("zapret_gui_config.json"));
        let _ = fs::remove_dir_all(install_dir.join("zapret"));
    }

    // Schedule delayed removal of uninstall.exe (and install_dir if empty / remove_data)
    let cmd_str = if remove_data {
        format!(
            "ping -n 2 127.0.0.1 >nul & rmdir /s /q \"{}\"",
            install_dir.display()
        )
    } else {
        let uninst = install_dir.join("uninstall.exe");
        format!(
            "ping -n 2 127.0.0.1 >nul & del /f /q \"{}\" & rmdir \"{}\"",
            uninst.display(),
            install_dir.display()
        )
    };
    let _ = Command::new("cmd")
        .args(["/C", &cmd_str])
        .creation_flags(CREATE_NO_WINDOW)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();

    report(1.0, "Zapret Control полностью удалён.");
    Ok(install_dir.to_path_buf())
}

struct InstallerApp {
    is_uninstall: bool,
    stage: Stage,
    install_dir_str: String,
    desktop_shortcut: bool,
    start_menu_shortcut: bool,
    autostart: bool,
    launch_after: bool,
    remove_data_on_uninstall: bool,
    progress: f32,
    status_line: String,
    logs: Vec<String>,
    error_msg: String,
    installed_exe: Option<PathBuf>,
    rx: Option<Receiver<WorkerEvent>>,
}

impl InstallerApp {
    fn new(cc: &eframe::CreationContext<'_>, is_uninstall: bool) -> Self {
        let mut visuals = egui::Visuals::dark();
        visuals.panel_fill = Color32::from_rgb(11, 15, 23);
        visuals.window_fill = Color32::from_rgb(11, 15, 23);
        visuals.widgets.noninteractive.bg_fill = Color32::from_rgb(19, 26, 38);
        visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(34, 45, 64));
        visuals.widgets.inactive.bg_fill = Color32::from_rgb(30, 41, 59);
        visuals.widgets.hovered.bg_fill = Color32::from_rgb(51, 65, 85);
        visuals.widgets.inactive.rounding = Rounding::same(8.0);
        visuals.widgets.hovered.rounding = Rounding::same(8.0);
        visuals.selection.bg_fill = Color32::from_rgb(99, 102, 241);
        cc.egui_ctx.set_visuals(visuals);

        let dir = if is_uninstall {
            find_installed_dir()
        } else {
            default_install_dir()
        };

        Self {
            is_uninstall,
            stage: Stage::Options,
            install_dir_str: dir.display().to_string(),
            desktop_shortcut: true,
            start_menu_shortcut: true,
            autostart: false,
            launch_after: true,
            remove_data_on_uninstall: false,
            progress: 0.0,
            status_line: String::new(),
            logs: Vec::new(),
            error_msg: String::new(),
            installed_exe: None,
            rx: None,
        }
    }

    fn start_install(&mut self) {
        self.stage = Stage::Working;
        self.progress = 0.05;
        self.logs.clear();
        let cfg = InstallConfig {
            install_dir: PathBuf::from(self.install_dir_str.trim()),
            desktop_shortcut: self.desktop_shortcut,
            start_menu_shortcut: self.start_menu_shortcut,
            autostart: self.autostart,
        };
        let (tx, rx) = channel();
        self.rx = Some(rx);
        std::thread::spawn(move || {
            let res = perform_install(&cfg, &|p, msg| {
                let _ = tx.send(WorkerEvent::Progress(p, msg.to_string()));
            });
            let _ = tx.send(WorkerEvent::Finished(res));
        });
    }

    fn start_uninstall(&mut self) {
        self.stage = Stage::Working;
        self.progress = 0.05;
        self.logs.clear();
        let dir = PathBuf::from(self.install_dir_str.trim());
        let remove_data = self.remove_data_on_uninstall;
        let (tx, rx) = channel();
        self.rx = Some(rx);
        std::thread::spawn(move || {
            let res = perform_uninstall(&dir, remove_data, &|p, msg| {
                let _ = tx.send(WorkerEvent::Progress(p, msg.to_string()));
            });
            let _ = tx.send(WorkerEvent::Finished(res));
        });
    }
}

impl eframe::App for InstallerApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if let Some(ref rx) = self.rx {
            while let Ok(ev) = rx.try_recv() {
                match ev {
                    WorkerEvent::Progress(p, msg) => {
                        self.progress = p;
                        self.status_line = msg.clone();
                        self.logs.push(msg);
                    }
                    WorkerEvent::Finished(Ok(path)) => {
                        self.progress = 1.0;
                        self.installed_exe = Some(path);
                        self.stage = Stage::Done;
                        self.rx = None;
                        break;
                    }
                    WorkerEvent::Finished(Err(err)) => {
                        self.error_msg = err;
                        self.stage = Stage::Failed;
                        self.rx = None;
                        break;
                    }
                }
            }
        }

        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(Color32::from_rgb(11, 15, 23))
                    .inner_margin(egui::Margin::same(22.0)),
            )
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(if self.is_uninstall {
                        "Удаление Zapret Control"
                    } else {
                        "Установка Zapret Control"
                    })
                    .size(22.0)
                    .strong()
                    .color(Color32::from_rgb(248, 250, 252)),
                );
                ui.label(
                    RichText::new(format!("Версия v{APP_VERSION} • GUI-менеджер для обхода DPI (Windows x64)"))
                        .size(12.5)
                        .color(Color32::from_rgb(148, 163, 184)),
                );
                ui.add_space(16.0);

                let card = egui::Frame::none()
                    .fill(Color32::from_rgb(19, 26, 38))
                    .stroke(Stroke::new(1.0_f32, Color32::from_rgb(34, 45, 64)))
                    .rounding(Rounding::same(12.0))
                    .inner_margin(egui::Margin::same(16.0));

                match self.stage {
                    Stage::Options => {
                        card.show(ui, |ui| {
                            if self.is_uninstall {
                                ui.label(
                                    RichText::new(format!(
                                        "Программа будет удалена из:\n{}",
                                        self.install_dir_str
                                    ))
                                    .size(13.5),
                                );
                                ui.add_space(10.0);
                                ui.checkbox(
                                    &mut self.remove_data_on_uninstall,
                                    "Удалить также папку zapret-discord-youtube и настройки",
                                );
                            } else {
                                ui.label(RichText::new("Папка установки:").strong());
                                ui.add_space(4.0);
                                ui.horizontal(|ui| {
                                    ui.add(
                                        egui::TextEdit::singleline(&mut self.install_dir_str)
                                            .desired_width(400.0),
                                    );
                                    if ui.button("Обзор…").clicked() {
                                        if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                                            self.install_dir_str =
                                                folder.join("Zapret Control").display().to_string();
                                        }
                                    }
                                });
                                ui.add_space(12.0);
                                ui.label(RichText::new("Параметры:").strong());
                                ui.add_space(4.0);
                                ui.checkbox(&mut self.desktop_shortcut, "Создать ярлык на Рабочем столе");
                                ui.checkbox(&mut self.start_menu_shortcut, "Добавить в меню «Пуск»");
                                ui.checkbox(&mut self.autostart, "Запускать вместе с Windows (в трее)");
                                ui.checkbox(&mut self.launch_after, "Запустить Zapret Control после установки");
                            }
                        });

                        ui.add_space(18.0);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::BOTTOM), |ui| {
                            if self.is_uninstall {
                                let btn = egui::Button::new(
                                    RichText::new("Удалить").strong().color(Color32::WHITE),
                                )
                                .fill(Color32::from_rgb(239, 68, 68))
                                .min_size(Vec2::new(140.0, 38.0));
                                if ui.add(btn).clicked() {
                                    self.start_uninstall();
                                }
                            } else {
                                let btn = egui::Button::new(
                                    RichText::new("Установить")
                                        .strong()
                                        .color(Color32::from_rgb(2, 44, 34)),
                                )
                                .fill(Color32::from_rgb(16, 185, 129))
                                .min_size(Vec2::new(150.0, 38.0));
                                if ui.add(btn).clicked() {
                                    self.start_install();
                                }
                            }
                            if ui.add(egui::Button::new("Отмена").min_size(Vec2::new(100.0, 38.0))).clicked() {
                                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            }
                        });
                    }
                    Stage::Working => {
                        card.show(ui, |ui| {
                            ui.label(RichText::new(&self.status_line).strong());
                            ui.add_space(8.0);
                            ui.add(egui::ProgressBar::new(self.progress).show_percentage());
                            ui.add_space(10.0);
                            for l in &self.logs {
                                ui.label(
                                    RichText::new(format!("• {l}"))
                                        .size(12.0)
                                        .color(Color32::from_rgb(148, 163, 184)),
                                );
                            }
                        });
                        ctx.request_repaint_after(Duration::from_millis(80));
                    }
                    Stage::Done => {
                        card.show(ui, |ui| {
                            ui.label(
                                RichText::new(if self.is_uninstall {
                                    "✅ Zapret Control удалён с компьютера."
                                } else {
                                    "✅ Zapret Control успешно установлен!"
                                })
                                .size(16.0)
                                .strong()
                                .color(Color32::from_rgb(52, 211, 153)),
                            );
                            ui.add_space(8.0);
                            if !self.is_uninstall {
                                ui.label(
                                    RichText::new(format!("Папка: {}", self.install_dir_str))
                                        .color(Color32::from_rgb(148, 163, 184)),
                                );
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new("При первом запуске программа автоматически скачает zapret-discord-youtube с GitHub.")
                                        .size(12.0)
                                        .color(Color32::from_rgb(148, 163, 184)),
                                );
                            }
                        });

                        ui.add_space(18.0);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::BOTTOM), |ui| {
                            let done_btn = egui::Button::new(
                                RichText::new(if !self.is_uninstall && self.launch_after {
                                    "Запустить и закрыть"
                                } else {
                                    "Готово"
                                })
                                .strong()
                                .color(Color32::from_rgb(2, 44, 34)),
                            )
                            .fill(Color32::from_rgb(16, 185, 129))
                            .min_size(Vec2::new(165.0, 38.0));

                            if ui.add(done_btn).clicked() {
                                if !self.is_uninstall && self.launch_after {
                                    if let Some(ref exe) = self.installed_exe {
                                        let _ = Command::new(exe).spawn();
                                    }
                                }
                                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            }
                        });
                    }
                    Stage::Failed => {
                        card.show(ui, |ui| {
                            ui.label(
                                RichText::new("❌ Ошибка")
                                    .size(16.0)
                                    .strong()
                                    .color(Color32::from_rgb(239, 68, 68)),
                            );
                            ui.add_space(6.0);
                            ui.label(&self.error_msg);
                        });
                        ui.add_space(18.0);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::BOTTOM), |ui| {
                            if ui.add(egui::Button::new("Закрыть").min_size(Vec2::new(110.0, 36.0))).clicked() {
                                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            }
                        });
                    }
                }
            });
    }
}

fn load_window_icon() -> Option<egui::IconData> {
    let img = image::load_from_memory(EMBEDDED_PNG).ok()?.into_rgba8();
    let (width, height) = img.dimensions();
    Some(egui::IconData {
        rgba: img.into_raw(),
        width,
        height,
    })
}

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let is_uninstall = args.iter().any(|a| a.eq_ignore_ascii_case("--uninstall"));
    let is_silent = args.iter().any(|a| a.eq_ignore_ascii_case("--silent") || a.eq_ignore_ascii_case("/S"));

    if is_silent && !is_uninstall {
        let cfg = InstallConfig {
            install_dir: default_install_dir(),
            desktop_shortcut: true,
            start_menu_shortcut: true,
            autostart: false,
        };
        if let Err(e) = perform_install(&cfg, &|_, _| {}) {
            eprintln!("Install error: {e}");
            std::process::exit(1);
        }
        return Ok(());
    }

    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([600.0, 410.0])
        .with_resizable(false);
    if let Some(icon) = load_window_icon() {
        viewport = viewport.with_icon(Arc::new(icon));
    }

    eframe::run_native(
        if is_uninstall {
            "Удаление Zapret Control"
        } else {
            "Установка Zapret Control"
        },
        eframe::NativeOptions {
            viewport,
            ..Default::default()
        },
        Box::new(move |cc| Ok(Box::new(InstallerApp::new(cc, is_uninstall)))),
    )
}
