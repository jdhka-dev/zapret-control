#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::fs;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, Id, Pos2, RichText, Rounding, Stroke, Vec2};

const CREATE_NO_WINDOW: u32 = 0x08000000;
const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
const UNINSTALL_REG_KEY: &str =
    r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\ZapretControl";
const UNINSTALL_REG_KEY_WOW: &str =
    r"HKLM\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\ZapretControl";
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
    // Gracefully ask zapret-control.exe to close first so it removes its tray icon cleanly
    let _ = Command::new("taskkill")
        .args(["/IM", "zapret-control.exe"])
        .creation_flags(CREATE_NO_WINDOW)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    std::thread::sleep(Duration::from_millis(450));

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
    std::thread::sleep(Duration::from_millis(350));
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

fn desktop_link_paths() -> Vec<PathBuf> {
    let mut list = Vec::new();
    if let Some(pub_dir) = std::env::var_os("PUBLIC") {
        list.push(PathBuf::from(pub_dir).join("Desktop").join("Zapret Control.lnk"));
    }
    if let Some(usr_dir) = std::env::var_os("USERPROFILE") {
        list.push(PathBuf::from(usr_dir).join("Desktop").join("Zapret Control.lnk"));
    }
    list
}

fn start_menu_dirs() -> Vec<PathBuf> {
    let mut list = Vec::new();
    if let Some(pd) = std::env::var_os("ProgramData") {
        list.push(
            PathBuf::from(pd)
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs")
                .join("Zapret Control"),
        );
    }
    if let Some(ad) = std::env::var_os("APPDATA") {
        list.push(
            PathBuf::from(ad)
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs")
                .join("Zapret Control"),
        );
    }
    list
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
        if let Some(lnk) = desktop_link_paths().into_iter().next() {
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
        if let Some(sm) = start_menu_dirs().into_iter().next() {
            create_shortcut(
                &sm.join("Zapret Control.lnk"),
                &app_exe,
                &cfg.install_dir,
                &ico_path,
                "",
                "Zapret Control — GUI для обхода DPI",
            )?;
            if uninst_exe.is_file() {
                let temp_wd = std::env::temp_dir();
                create_shortcut(
                    &sm.join("Удалить Zapret Control.lnk"),
                    &uninst_exe,
                    &temp_wd,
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
    let quiet_uninst_cmd = format!("\"{}\" --uninstall --silent", uninst_exe.display());
    reg_add_sz("DisplayName", "Zapret Control")?;
    reg_add_sz("DisplayVersion", APP_VERSION)?;
    reg_add_sz("Publisher", "jdhka-dev")?;
    reg_add_sz("InstallLocation", &cfg.install_dir.display().to_string())?;
    reg_add_sz("DisplayIcon", &ico_path.display().to_string())?;
    reg_add_sz("UninstallString", &uninst_cmd)?;
    reg_add_sz("QuietUninstallString", &quiet_uninst_cmd)?;
    reg_add_sz("URLInfoAbout", "https://github.com/jdhka-dev/zapret-control")?;
    reg_add_dword("EstimatedSize", size_kb)?;
    reg_add_dword("NoModify", 1)?;
    reg_add_dword("NoRepair", 1)?;

    if cfg.autostart {
        report(0.92, "Настройка автозапуска с Windows...");
        let tr = format!("\"{}\" --minimized", app_exe.display());
        let _ = Command::new("schtasks")
            .args([
                "/create", "/tn", TASK_NAME, "/tr", &tr, "/sc", "onlogon", "/rl", "highest", "/f",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }

    report(1.0, "Установка успешно завершена!");
    Ok(app_exe)
}

fn query_installed_dir_from_registry() -> Option<PathBuf> {
    let out = Command::new("reg")
        .args(["query", UNINSTALL_REG_KEY, "/v", "InstallLocation"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines() {
        if let Some((_, val)) = line.split_once("REG_SZ") {
            let p = PathBuf::from(val.trim());
            if p.is_dir() {
                return Some(p);
            }
        }
    }
    None
}

fn find_installed_dir() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            if dir.join("zapret-control.exe").is_file() || dir.join("uninstall.exe").is_file() {
                return dir.to_path_buf();
            }
        }
    }
    if let Some(reg_dir) = query_installed_dir_from_registry() {
        return reg_dir;
    }
    default_install_dir()
}

fn is_self_inside_dir(dir: &Path) -> bool {
    let Ok(self_exe) = std::env::current_exe() else {
        return false;
    };
    let clean_self = self_exe.to_string_lossy().to_ascii_lowercase();
    let clean_dir = dir.to_string_lossy().to_ascii_lowercase();
    clean_self.starts_with(&clean_dir)
}

fn schedule_delayed_self_cleanup(install_dir: &Path, remove_dir_tree: bool) {
    let temp = std::env::temp_dir();
    let _ = std::env::set_current_dir(&temp);
    let uninst = install_dir.join("uninstall.exe");
    let dir_arg = install_dir.display().to_string();
    let uninst_arg = uninst.display().to_string();

    // Retry up to 20 times (~1s apart) until the exiting uninstall.exe releases its file lock
    let ps_cmd = if remove_dir_tree {
        "$d=$env:ZC_DIR; for($i=0;$i -lt 20;$i++){ Start-Sleep -Milliseconds 600; try{ if(Test-Path -LiteralPath $d){ Remove-Item -LiteralPath $d -Recurse -Force -ErrorAction Stop }; break } catch {} }"
    } else {
        "$u=$env:ZC_UNINST; $d=$env:ZC_DIR; for($i=0;$i -lt 20;$i++){ Start-Sleep -Milliseconds 600; try{ if(Test-Path -LiteralPath $u){ Remove-Item -LiteralPath $u -Force -ErrorAction Stop }; if((Test-Path -LiteralPath $d) -and ((Get-ChildItem -LiteralPath $d -Force | Measure-Object).Count -eq 0)){ Remove-Item -LiteralPath $d -Force -ErrorAction SilentlyContinue }; break } catch {} }"
    };

    let _ = Command::new("powershell.exe")
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", ps_cmd])
        .current_dir(&temp)
        .env("ZC_DIR", &dir_arg)
        .env("ZC_UNINST", &uninst_arg)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

fn perform_uninstall(
    install_dir: &Path,
    remove_data: bool,
    report: &dyn Fn(f32, &str),
) -> Result<PathBuf, String> {
    let _ = std::env::set_current_dir(std::env::temp_dir());

    report(0.15, "Остановка Zapret Control и драйвера WinDivert...");
    stop_running_processes();

    report(0.35, "Удаление задачи автозапуска Windows...");
    let _ = Command::new("schtasks")
        .args(["/delete", "/tn", TASK_NAME, "/f"])
        .creation_flags(CREATE_NO_WINDOW)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();

    report(0.55, "Удаление ярлыков на Рабочем столе и в меню «Пуск»...");
    for lnk in desktop_link_paths() {
        let _ = fs::remove_file(lnk);
    }
    for sm in start_menu_dirs() {
        let _ = fs::remove_dir_all(sm);
    }

    report(0.75, "Удаление записи из реестра Windows...");
    let _ = Command::new("reg")
        .args(["delete", r"HKCU\Software\Classes\AppUserModelId\jdhka.ZapretControl", "/f"])
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    for key in [UNINSTALL_REG_KEY, UNINSTALL_REG_KEY_WOW] {
        let _ = Command::new("reg")
            .args(["delete", key, "/f"])
            .creation_flags(CREATE_NO_WINDOW)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }

    report(0.90, "Удаление файлов программы...");
    remove_install_files(install_dir, remove_data)?;
    report(1.0, "Zapret Control полностью удалён.");
    Ok(install_dir.to_path_buf())
}

fn remove_install_files(install_dir: &Path, remove_data: bool) -> Result<(), String> {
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
        let p = install_dir.join(fname);
        if p.exists() {
            let _ = fs::remove_file(&p);
        }
    }

    if remove_data {
        let _ = fs::remove_file(install_dir.join("zapret_gui_config.json"));
        let _ = fs::remove_dir_all(install_dir.join("zapret"));
    }

    // If running from outside install_dir (e.g. ZapretControl-Setup.exe), remove uninstall.exe + folder right away
    if !is_self_inside_dir(install_dir) {
        let _ = fs::remove_file(install_dir.join("uninstall.exe"));
        if remove_data {
            let _ = fs::remove_dir_all(install_dir);
        } else {
            let _ = fs::remove_dir(install_dir);
        }
    }

    if install_dir.join("zapret-control.exe").is_file() {
        return Err(
            "Не удалось удалить zapret-control.exe (возможно, нет прав администратора или файл заблокирован)"
                .to_string(),
        );
    }

    Ok(())
}

struct InstallerApp {
    is_uninstall: bool,
    already_installed: bool,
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
    cleanup_pending: Option<(PathBuf, bool)>,
    cleanup_triggered: bool,
    stage_anim_start: Instant,
    logo_tex: Option<egui::TextureHandle>,
    rx: Option<Receiver<WorkerEvent>>,
}

fn ease_out_cubic(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv
}

fn draw_animated_check(painter: &egui::Painter, center: Pos2, radius: f32, progress: f32, col: Color32) {
    let p = ease_out_cubic(progress);
    painter.circle_stroke(center, radius * p, Stroke::new(2.0_f32, col));
    if p > 0.2 {
        let s = ((p - 0.2) / 0.8).clamp(0.0, 1.0);
        let a = Pos2::new(center.x - radius * 0.42, center.y + radius * 0.05);
        let b = Pos2::new(center.x - radius * 0.10, center.y + radius * 0.36);
        let c = Pos2::new(center.x + radius * 0.45, center.y - radius * 0.30);
        let seg1 = (s * 2.0).clamp(0.0, 1.0);
        let ab = Pos2::new(a.x + (b.x - a.x) * seg1, a.y + (b.y - a.y) * seg1);
        painter.line_segment([a, ab], Stroke::new(2.2_f32, col));
        if s > 0.5 {
            let seg2 = ((s - 0.5) * 2.0).clamp(0.0, 1.0);
            let bc = Pos2::new(b.x + (c.x - b.x) * seg2, b.y + (c.y - b.y) * seg2);
            painter.line_segment([b, bc], Stroke::new(2.2_f32, col));
        }
    }
}

fn configure_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let windir = std::env::var_os("WINDIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let fonts_dir = windir.join("Fonts");
    let mut prop_names = Vec::new();
    if let Ok(bytes) = fs::read(fonts_dir.join("segoeui.ttf")) {
        fonts
            .font_data
            .insert("segoe_ui".to_owned(), egui::FontData::from_owned(bytes).into());
        prop_names.push("segoe_ui".to_owned());
    }
    if let Ok(bytes) = fs::read(fonts_dir.join("seguisym.ttf")) {
        fonts
            .font_data
            .insert("segoe_sym".to_owned(), egui::FontData::from_owned(bytes).into());
        prop_names.push("segoe_sym".to_owned());
    }
    if !prop_names.is_empty() {
        if let Some(list) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
            for (i, name) in prop_names.into_iter().enumerate() {
                list.insert(i, name);
            }
        }
    }
    ctx.set_fonts(fonts);
}

fn load_logo_texture(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    let img = image::load_from_memory(EMBEDDED_PNG).ok()?.into_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    let color_img = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
    Some(ctx.load_texture("setup_logo", color_img, egui::TextureOptions::LINEAR))
}

impl InstallerApp {
    fn new(cc: &eframe::CreationContext<'_>, is_uninstall: bool) -> Self {
        configure_fonts(&cc.egui_ctx);
        let logo_tex = load_logo_texture(&cc.egui_ctx);
        cc.egui_ctx.set_theme(egui::Theme::Dark);
        let mut style = (*cc.egui_ctx.style_of(egui::Theme::Dark)).clone();
        style.spacing.item_spacing = Vec2::new(10.0, 10.0);
        style.spacing.button_padding = Vec2::new(12.0, 7.0);
        let mut visuals = egui::Visuals::dark();
        visuals.panel_fill = Color32::from_rgb(8, 12, 20);
        visuals.window_fill = Color32::from_rgb(8, 12, 20);
        visuals.widgets.noninteractive.bg_fill = Color32::from_rgb(17, 24, 39);
        visuals.widgets.noninteractive.bg_stroke =
            Stroke::new(1.0_f32, Color32::from_rgb(33, 45, 69));
        visuals.widgets.inactive.bg_fill = Color32::from_rgb(22, 31, 49);
        visuals.widgets.hovered.bg_fill = Color32::from_rgb(36, 49, 75);
        visuals.widgets.inactive.rounding = Rounding::same(9.0);
        visuals.widgets.hovered.rounding = Rounding::same(9.0);
        visuals.selection.bg_fill = Color32::from_rgb(99, 102, 241);
        style.visuals = visuals;
        cc.egui_ctx.set_style_of(egui::Theme::Dark, style);

        let dir = if is_uninstall {
            find_installed_dir()
        } else {
            query_installed_dir_from_registry().unwrap_or_else(default_install_dir)
        };
        let already_installed = !is_uninstall && dir.join("zapret-control.exe").is_file();

        Self {
            is_uninstall,
            already_installed,
            stage: Stage::Options,
            install_dir_str: dir.display().to_string(),
            desktop_shortcut: true,
            start_menu_shortcut: true,
            autostart: false,
            launch_after: true,
            remove_data_on_uninstall: true,
            progress: 0.0,
            status_line: String::new(),
            logs: Vec::new(),
            error_msg: String::new(),
            installed_exe: None,
            cleanup_pending: None,
            cleanup_triggered: false,
            stage_anim_start: Instant::now(),
            logo_tex,
            rx: None,
        }
    }

    fn start_install(&mut self) {
        self.stage = Stage::Working;
        self.stage_anim_start = Instant::now();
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
        self.is_uninstall = true;
        self.stage = Stage::Working;
        self.stage_anim_start = Instant::now();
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

    fn trigger_cleanup_once(&mut self) {
        if !self.cleanup_triggered {
            if let Some((ref dir, remove_data)) = self.cleanup_pending {
                if is_self_inside_dir(dir) {
                    schedule_delayed_self_cleanup(dir, remove_data);
                }
            }
            self.cleanup_triggered = true;
        }
    }
}

impl eframe::App for InstallerApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if ctx.input(|i| i.viewport().close_requested()) {
            self.trigger_cleanup_once();
        }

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
                        if self.is_uninstall {
                            self.cleanup_pending = Some((path, self.remove_data_on_uninstall));
                        } else {
                            self.installed_exe = Some(path);
                        }
                        self.stage = Stage::Done;
                        self.stage_anim_start = Instant::now();
                        self.rx = None;
                        break;
                    }
                    WorkerEvent::Finished(Err(err)) => {
                        self.error_msg = err;
                        self.stage = Stage::Failed;
                        self.stage_anim_start = Instant::now();
                        self.rx = None;
                        break;
                    }
                }
            }
        }

        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(Color32::from_rgb(8, 12, 20))
                    .inner_margin(egui::Margin::same(22.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if let Some(ref tex) = self.logo_tex {
                        ui.add(egui::Image::new((tex.id(), Vec2::splat(42.0))));
                    }
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(
                            RichText::new(if self.is_uninstall {
                                "Удаление Zapret Control"
                            } else {
                                "Установка Zapret Control"
                            })
                            .size(21.0)
                            .strong()
                            .color(Color32::from_rgb(248, 250, 252)),
                        );
                        ui.label(
                            RichText::new(format!(
                                "Версия v{APP_VERSION} • GUI-менеджер для обхода DPI (Windows x64)"
                            ))
                            .size(12.5)
                            .color(Color32::from_rgb(148, 163, 184)),
                        );
                    });
                });
                ui.add_space(16.0);

                let card = egui::Frame::none()
                    .fill(Color32::from_rgb(17, 24, 39))
                    .stroke(Stroke::new(1.0_f32, Color32::from_rgb(33, 45, 69)))
                    .rounding(Rounding::same(14.0))
                    .inner_margin(egui::Margin::same(18.0));

                let stage_t = (self.stage_anim_start.elapsed().as_secs_f32() / 0.25).clamp(0.0, 1.0);
                let stage_ease = ease_out_cubic(stage_t);
                ui.set_opacity(0.35 + 0.65 * stage_ease);
                if stage_t < 1.0 {
                    ui.add_space((1.0 - stage_ease) * 10.0);
                    ctx.request_repaint();
                }

                match self.stage {
                    Stage::Options => {
                        card.show(ui, |ui| {
                            if self.is_uninstall {
                                ui.label(
                                    RichText::new(format!(
                                        "Программа будет полностью удалена из:\n{}",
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
                                if self.already_installed {
                                    ui.label(
                                        RichText::new("Zapret Control уже установлен — можно обновить или удалить.")
                                            .size(12.5)
                                            .color(Color32::from_rgb(52, 211, 153)),
                                    );
                                    ui.add_space(6.0);
                                }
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
                                    RichText::new(if self.already_installed {
                                        "Обновить / Переустановить"
                                    } else {
                                        "Установить"
                                    })
                                    .strong()
                                    .color(Color32::from_rgb(2, 44, 34)),
                                )
                                .fill(Color32::from_rgb(16, 185, 129))
                                .min_size(Vec2::new(150.0, 38.0));
                                if ui.add(btn).clicked() {
                                    self.start_install();
                                }

                                if self.already_installed {
                                    let uninst_btn = egui::Button::new(
                                        RichText::new("Удалить установленный")
                                            .strong()
                                            .color(Color32::WHITE),
                                    )
                                    .fill(Color32::from_rgb(239, 68, 68))
                                    .min_size(Vec2::new(175.0, 38.0));
                                    if ui.add(uninst_btn).clicked() {
                                        self.start_uninstall();
                                    }
                                }
                            }
                            if ui
                                .add(egui::Button::new("Отмена").min_size(Vec2::new(100.0, 38.0)))
                                .clicked()
                            {
                                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            }
                        });
                    }
                    Stage::Working => {
                        let smooth_p = ctx.animate_value_with_time(
                            Id::new("setup_prog"),
                            self.progress,
                            0.20,
                        );
                        card.show(ui, |ui| {
                            ui.label(RichText::new(&self.status_line).strong());
                            ui.add_space(8.0);
                            ui.add(
                                egui::ProgressBar::new(smooth_p)
                                    .fill(Color32::from_rgb(99, 102, 241))
                                    .show_percentage(),
                            );
                            ui.add_space(10.0);
                            for l in &self.logs {
                                ui.label(
                                    RichText::new(format!("• {l}"))
                                        .size(12.0)
                                        .color(Color32::from_rgb(148, 163, 184)),
                                );
                            }
                        });
                        ctx.request_repaint();
                    }
                    Stage::Done => {
                        let done_t = (self.stage_anim_start.elapsed().as_secs_f32() / 0.45).clamp(0.0, 1.0);
                        if done_t < 1.0 {
                            ctx.request_repaint();
                        }
                        card.show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let (icon_r, _) = ui.allocate_exact_size(Vec2::splat(26.0), egui::Sense::hover());
                                draw_animated_check(
                                    ui.painter(),
                                    icon_r.center(),
                                    11.0,
                                    done_t,
                                    Color32::from_rgb(52, 211, 153),
                                );
                                ui.label(
                                    RichText::new(if self.is_uninstall {
                                        "Zapret Control полностью удалён с компьютера."
                                    } else {
                                        "Zapret Control успешно установлен!"
                                    })
                                    .size(16.0)
                                    .strong()
                                    .color(Color32::from_rgb(52, 211, 153)),
                                );
                            });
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
                                if self.is_uninstall {
                                    self.trigger_cleanup_once();
                                } else if self.launch_after {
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
                                RichText::new("Ошибка")
                                    .size(16.0)
                                    .strong()
                                    .color(Color32::from_rgb(239, 68, 68)),
                            );
                            ui.add_space(6.0);
                            ui.label(&self.error_msg);
                        });
                        ui.add_space(18.0);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::BOTTOM), |ui| {
                            if ui
                                .add(egui::Button::new("Закрыть").min_size(Vec2::new(110.0, 36.0)))
                                .clicked()
                            {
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

fn is_uninstall_invocation(args: &[String]) -> bool {
    if args.iter().any(|a| a.eq_ignore_ascii_case("--uninstall")) {
        return true;
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(name) = exe.file_name().and_then(|n| n.to_str()) {
            if name.to_ascii_lowercase().starts_with("uninstall") {
                return true;
            }
        }
    }
    false
}

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let is_uninstall = is_uninstall_invocation(&args);
    let is_silent = args
        .iter()
        .any(|a| a.eq_ignore_ascii_case("--silent") || a.eq_ignore_ascii_case("/S"));

    if is_uninstall {
        let _ = std::env::set_current_dir(std::env::temp_dir());
    }

    if is_silent {
        if is_uninstall {
            let dir = find_installed_dir();
            if let Err(e) = perform_uninstall(&dir, true, &|_, _| {}) {
                eprintln!("Uninstall error: {e}");
                std::process::exit(1);
            }
            if is_self_inside_dir(&dir) {
                schedule_delayed_self_cleanup(&dir, true);
            }
        } else {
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
        }
        return Ok(());
    }

    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([600.0, 420.0])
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_uninstall_invocation_flags() {
        assert!(is_uninstall_invocation(&["setup.exe".into(), "--uninstall".into()]));
        assert!(is_uninstall_invocation(&["setup.exe".into(), "--UNINSTALL".into()]));
    }

    #[test]
    fn test_remove_install_files() {
        check_cleanup(true);
    }

    #[test]
    fn test_keep_user_data() {
        check_cleanup(false);
    }

    fn check_cleanup(remove_data: bool) {
        let dir = std::env::temp_dir().join(format!(
            "zapret_cleanup_{}_{remove_data}", std::process::id()
        ));
        fs::create_dir(&dir).unwrap();
        fs::create_dir_all(dir.join("zapret").join("bin")).unwrap();
        fs::write(dir.join("zapret-control.exe"), b"dummy").unwrap();
        fs::write(dir.join("zapret.ico"), b"dummy").unwrap();
        fs::write(dir.join("README.md"), b"dummy").unwrap();
        fs::write(dir.join("uninstall.exe"), b"dummy").unwrap();
        fs::write(dir.join("zapret_gui_config.json"), b"{}").unwrap();
        fs::write(dir.join("zapret").join("bin").join("winws2.exe"), b"dummy").unwrap();

        remove_install_files(&dir, remove_data).unwrap();
        assert!(!dir.join("zapret-control.exe").exists());
        assert!(!dir.join("uninstall.exe").exists());
        if remove_data {
            assert!(!dir.exists());
        } else {
            assert!(dir.join("zapret_gui_config.json").is_file());
            assert!(dir.join("zapret/bin/winws2.exe").is_file());
            fs::remove_dir_all(dir).unwrap();
        }
    }
}
