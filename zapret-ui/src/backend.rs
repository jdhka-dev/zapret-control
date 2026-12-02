use std::collections::HashMap;
use std::fs;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sysinfo::{ProcessesToUpdate, System};

pub const CREATE_NO_WINDOW: u32 = 0x08000000;
const CONFIG_FILENAME: &str = "zapret_gui_config.json";
const TASK_NAME: &str = "ZapretControlRust";
const IPSET_UPDATE_URL: &str =
    "https://raw.githubusercontent.com/Flowseal/zapret-discord-youtube/refs/heads/main/.service/ipset-service.txt";
const ZAPRET_RELEASE_API: &str =
    "https://api.github.com/repos/Flowseal/zapret-discord-youtube/releases/latest";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GameFilterMode {
    Disabled,
    All,
    Tcp,
    Udp,
}

impl GameFilterMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::All => "all",
            Self::Tcp => "tcp",
            Self::Udp => "udp",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Disabled => "Выключен",
            Self::All => "TCP + UDP (1024-65535)",
            Self::Tcp => "Только TCP",
            Self::Udp => "Только UDP",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s.trim().to_lowercase().as_str() {
            "all" => Self::All,
            "tcp" => Self::Tcp,
            "udp" => Self::Udp,
            _ => Self::Disabled,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IpsetMode {
    Loaded,
    None,
    Any,
}

impl IpsetMode {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Loaded => "loaded (по списку)",
            Self::None => "none (отключён)",
            Self::Any => "any (весь трафик)",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CachedScanResult {
    pub status: String,
    pub passed: usize,
    pub total: usize,
    pub avg_ping_ms: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub zapret_dir: String,
    pub last_strategy: String,
    pub minimize_to_tray: bool,
    pub auto_start_zapret: bool,
    pub scan_results: HashMap<String, CachedScanResult>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            zapret_dir: String::new(),
            last_strategy: "general.bat".to_string(),
            minimize_to_tray: true,
            auto_start_zapret: false,
            scan_results: HashMap::new(),
        }
    }
}

impl AppConfig {
    pub fn config_path() -> PathBuf {
        get_app_base_dir().join(CONFIG_FILENAME)
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        if let Ok(text) = fs::read_to_string(&path) {
            if let Ok(cfg) = serde_json::from_str::<AppConfig>(&text) {
                return cfg;
            }
        }
        Self::default()
    }

    pub fn save(&self) {
        let path = Self::config_path();
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = fs::write(path, json);
        }
    }
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct ScanTarget {
    pub name: String,
    pub url: String,
    pub group: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StrategyStatus {
    Pending,
    Testing,
    Ok,
    Partial,
    Failed,
    Error,
}

#[derive(Debug, Clone)]
pub struct StrategyResult {
    pub name: String,
    pub status: StrategyStatus,
    pub passed: usize,
    pub total: usize,
    pub avg_ping_ms: Option<f64>,
    pub error_msg: String,
}

pub enum ScanEvent {
    Progress {
        current: usize,
        total: usize,
        result: StrategyResult,
    },
    Finished(Vec<StrategyResult>),
}

pub fn get_app_base_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
}

pub fn find_zapret_dir(custom: Option<&str>) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(c) = custom {
        if !c.trim().is_empty() {
            candidates.push(PathBuf::from(c));
        }
    }

    let base = get_app_base_dir();
    candidates.push(base.clone());
    candidates.push(base.join("zapret"));

    // Also check current_dir and parent dirs (useful during `cargo run`)
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.clone());
        candidates.push(cwd.join("zapret"));
        if let Some(parent) = cwd.parent() {
            candidates.push(parent.to_path_buf());
            candidates.push(parent.join("zapret"));
        }
    }

    // Expand any `zapret` subdirectories
    let mut expanded = Vec::new();
    for dir in candidates {
        expanded.push(dir.clone());
        if dir.is_dir() {
            if let Ok(entries) = fs::read_dir(&dir) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if p.is_dir() {
                        expanded.push(p);
                    }
                }
            }
        }
    }

    for p in expanded {
        if p.join("bin").join("winws.exe").is_file() {
            // Avoid fs::canonicalize on Windows because \\?\ UNC prefix breaks Cygwin/winws.exe
            let clean = p
                .to_string_lossy()
                .strip_prefix(r"\\?\")
                .map(PathBuf::from)
                .unwrap_or(p);
            return Some(clean);
        }
    }
    None
}

pub fn ensure_user_lists(zapret_dir: &Path) {
    let lists = zapret_dir.join("lists");
    let _ = fs::create_dir_all(&lists);

    let ipset_excl = lists.join("ipset-exclude-user.txt");
    if !ipset_excl.exists() {
        let _ = fs::write(ipset_excl, "203.0.113.113/32\n");
    }
    let list_gen = lists.join("list-general-user.txt");
    if !list_gen.exists() {
        let _ = fs::write(list_gen, "# Never leave this file empty\ndomain.example.abc\n");
    }
    let list_excl = lists.join("list-exclude-user.txt");
    if !list_excl.exists() {
        let _ = fs::write(list_excl, "domain.example.abc\n");
    }
}

pub fn get_game_filter(zapret_dir: &Path) -> (GameFilterMode, String, String) {
    let mut mode = GameFilterMode::Disabled;
    let mut tcp = "1024-65535".to_string();
    let mut udp = "1024-65535".to_string();

    let flag = zapret_dir.join("utils").join("game_filter.enabled");
    if let Ok(text) = fs::read_to_string(flag) {
        for raw in text.lines() {
            let line = raw.trim();
            if let Some((k, v)) = line.split_once('=') {
                match k.trim().to_lowercase().as_str() {
                    "mode" => mode = GameFilterMode::from_str(v),
                    "tcp" if !v.trim().is_empty() => tcp = v.trim().to_string(),
                    "udp" if !v.trim().is_empty() => udp = v.trim().to_string(),
                    _ => {}
                }
            } else if matches!(line.to_lowercase().as_str(), "all" | "tcp" | "udp") {
                mode = GameFilterMode::from_str(line);
            }
        }
    }
    (mode, tcp, udp)
}

pub fn set_game_filter(zapret_dir: &Path, mode: GameFilterMode, tcp: &str, udp: &str) {
    let flag = zapret_dir.join("utils").join("game_filter.enabled");
    if let Some(parent) = flag.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let content = format!("mode={}\ntcp={}\nudp={}\n", mode.as_str(), tcp, udp);
    let _ = fs::write(flag, content);
}

pub fn get_ipset_mode(zapret_dir: &Path) -> IpsetMode {
    let file = zapret_dir.join("lists").join("ipset-all.txt");
    let Ok(text) = fs::read_to_string(file) else {
        return IpsetMode::Any;
    };
    let trimmed = text.trim();
    if trimmed.is_empty() {
        IpsetMode::Any
    } else if trimmed.contains("203.0.113.113/32") {
        IpsetMode::None
    } else {
        IpsetMode::Loaded
    }
}

pub fn set_ipset_mode(zapret_dir: &Path, target: IpsetMode) -> Result<String, String> {
    let list_file = zapret_dir.join("lists").join("ipset-all.txt");
    let backup_file = zapret_dir.join("lists").join("ipset-all.txt.backup");
    let current = get_ipset_mode(zapret_dir);

    if current == target {
        return Ok(format!("IPSet уже в режиме {:?}", target));
    }

    if current == IpsetMode::Loaded && list_file.is_file() {
        let _ = fs::remove_file(&backup_file);
        fs::rename(&list_file, &backup_file).map_err(|e| e.to_string())?;
    }

    match target {
        IpsetMode::None => {
            fs::write(&list_file, "203.0.113.113/32\n").map_err(|e| e.to_string())?;
            Ok("IPSet переключён в режим: none".to_string())
        }
        IpsetMode::Any => {
            fs::write(&list_file, "").map_err(|e| e.to_string())?;
            Ok("IPSet переключён в режим: any".to_string())
        }
        IpsetMode::Loaded => {
            if backup_file.is_file() {
                let _ = fs::remove_file(&list_file);
                fs::rename(&backup_file, &list_file).map_err(|e| e.to_string())?;
                Ok("IPSet восстановлен в режим: loaded".to_string())
            } else {
                Err("Нет резервной копии ipset-all.txt.backup — нажмите «Обновить IPSet»".to_string())
            }
        }
    }
}

pub fn update_ipset_list(zapret_dir: &Path) -> Result<String, String> {
    let list_file = zapret_dir.join("lists").join("ipset-all.txt");
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|e| e.to_string())?;
    let body = client
        .get(IPSET_UPDATE_URL)
        .send()
        .and_then(|r| r.error_for_status())
        .and_then(|r| r.text())
        .map_err(|e| format!("Ошибка загрузки IPSet: {e}"))?;
    fs::write(list_file, body).map_err(|e| e.to_string())?;
    Ok("Список ipset-all.txt успешно обновлён".to_string())
}

pub fn list_strategies(zapret_dir: &Path) -> Vec<PathBuf> {
    let mut bats = Vec::new();
    if let Ok(entries) = fs::read_dir(zapret_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file() {
                if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                    let lower = name.to_lowercase();
                    if lower.starts_with("general") && lower.ends_with(".bat") {
                        bats.push(p);
                    }
                }
            }
        }
    }
    bats.sort_by(|a, b| {
        a.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase()
            .cmp(
                &b.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_lowercase(),
            )
    });
    bats
}

fn split_windows_args(input: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;

    for ch in input.chars() {
        match ch {
            '"' => {
                in_quotes = !in_quotes;
            }
            c if c.is_whitespace() && !in_quotes => {
                if !current.is_empty() {
                    args.push(std::mem::take(&mut current));
                }
            }
            c => current.push(c),
        }
    }
    if !current.is_empty() {
        args.push(current);
    }
    args
}

pub fn parse_bat_args(zapret_dir: &Path, bat_path: &Path) -> Result<(PathBuf, Vec<String>), String> {
    let raw = fs::read_to_string(bat_path).map_err(|e| format!("Не удалось прочитать файл: {e}"))?;
    // Join batch line continuations (`^` followed by newline)
    let normalized = raw.replace("^\r\n", " ").replace("^\n", " ");

    let winws_line = normalized
        .lines()
        .find(|l| {
            let low = l.to_lowercase();
            low.contains("winws.exe") || low.contains("winws2.exe")
        })
        .ok_or_else(|| format!("Команда winws.exe не найдена в {:?}", bat_path.file_name()))?;

    let low_line = winws_line.to_lowercase();
    let exe_name = if low_line.contains("winws2.exe") {
        "winws2.exe"
    } else {
        "winws.exe"
    };

    let marker_idx = low_line
        .find(exe_name)
        .ok_or_else(|| "Не удалось разобрать строку запуска".to_string())?;
    let mut after = &winws_line[marker_idx + exe_name.len()..];
    if let Some(stripped) = after.strip_prefix('"') {
        after = stripped;
    }

    let (gf_mode, tcp_range, udp_range) = get_game_filter(zapret_dir);
    let (gf, gf_tcp, gf_udp) = match gf_mode {
        GameFilterMode::All => (tcp_range.as_str(), tcp_range.as_str(), udp_range.as_str()),
        GameFilterMode::Tcp => (tcp_range.as_str(), tcp_range.as_str(), "12"),
        GameFilterMode::Udp => (udp_range.as_str(), "12", udp_range.as_str()),
        GameFilterMode::Disabled => ("12", "12", "12"),
    };

    let bin_str = format!("{}\\", zapret_dir.join("bin").display());
    let lists_str = format!("{}\\", zapret_dir.join("lists").display());

    let expanded = after
        .replace("%BIN%", &bin_str)
        .replace("%LISTS%", &lists_str)
        .replace("%GameFilter%", gf)
        .replace("%GameFilterTCP%", gf_tcp)
        .replace("%GameFilterUDP%", gf_udp);

    let args = split_windows_args(expanded.trim());
    let exe_path = zapret_dir.join("bin").join(exe_name);
    Ok((exe_path, args))
}

pub fn is_winws_running() -> bool {
    let mut sys = System::new();
    sys.refresh_processes(ProcessesToUpdate::All, true);
    sys.processes().values().any(|p| {
        let name = p.name().to_string_lossy().to_lowercase();
        name == "winws.exe" || name == "winws2.exe"
    })
}

pub fn stop_zapret() -> Result<String, String> {
    let _ = Command::new("sc")
        .args(["stop", "zapret"])
        .creation_flags(CREATE_NO_WINDOW)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();

    // Force-kill winws.exe / winws2.exe via taskkill first (most reliable on Windows)
    let _ = Command::new("taskkill")
        .args(["/F", "/T", "/IM", "winws.exe"])
        .creation_flags(CREATE_NO_WINDOW)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let _ = Command::new("taskkill")
        .args(["/F", "/T", "/IM", "winws2.exe"])
        .creation_flags(CREATE_NO_WINDOW)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();

    // Fallback via sysinfo
    let mut sys = System::new();
    sys.refresh_processes(ProcessesToUpdate::All, true);
    for proc in sys.processes().values() {
        let name = proc.name().to_string_lossy().to_lowercase();
        if name == "winws.exe" || name == "winws2.exe" {
            proc.kill();
        }
    }

    let start_wait = Instant::now();
    while is_winws_running() && start_wait.elapsed() < Duration::from_millis(2000) {
        std::thread::sleep(Duration::from_millis(100));
    }

    // Unload WinDivert kernel driver so filtering stops completely
    for drv in ["WinDivert", "WinDivert14"] {
        let _ = Command::new("sc")
            .args(["stop", drv])
            .creation_flags(CREATE_NO_WINDOW)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }

    if is_winws_running() {
        Err("Не удалось остановить winws.exe (нужны права администратора)".to_string())
    } else {
        Ok("Запрет остановлен".to_string())
    }
}

pub fn start_zapret(zapret_dir: &Path, strategy_name: &str) -> Result<(Child, String), String> {
    let bat_path = zapret_dir.join(strategy_name);
    let target_bat = if bat_path.is_file() {
        bat_path
    } else {
        list_strategies(zapret_dir)
            .into_iter()
            .next()
            .ok_or_else(|| "Не найдены файлы general*.bat".to_string())?
    };

    let chosen_name = target_bat
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string();

    ensure_user_lists(zapret_dir);
    let _ = stop_zapret();

    let (exe_path, args) = parse_bat_args(zapret_dir, &target_bat)?;
    if !exe_path.is_file() {
        return Err(format!("Файл не найден: {}", exe_path.display()));
    }

    let err_log_path = std::env::temp_dir().join("zapret_winws_err.log");
    let (stdout_cfg, stderr_cfg) = match fs::File::create(&err_log_path) {
        Ok(f) => {
            let f2 = f.try_clone().map(Stdio::from).unwrap_or_else(|_| Stdio::null());
            (Stdio::from(f), f2)
        }
        Err(_) => (Stdio::null(), Stdio::null()),
    };

    let mut child = Command::new(&exe_path)
        .args(&args)
        .current_dir(zapret_dir.join("bin"))
        .creation_flags(CREATE_NO_WINDOW)
        .stdout(stdout_cfg)
        .stderr(stderr_cfg)
        .spawn()
        .map_err(|e| format!("Ошибка запуска {}: {e}", chosen_name))?;

    std::thread::sleep(Duration::from_millis(550));
    if let Ok(Some(status)) = child.try_wait() {
        let details = fs::read_to_string(&err_log_path)
            .unwrap_or_default()
            .trim()
            .to_string();
        if details.is_empty() {
            return Err(format!(
                "winws.exe завершился сразу (код {:?}). Проверьте права администратора.",
                status.code()
            ));
        }
        return Err(format!(
            "winws.exe завершился (код {:?}): {}",
            status.code(),
            details
        ));
    }

    Ok((child, chosen_name))
}

pub fn load_scan_targets(zapret_dir: Option<&Path>) -> Vec<ScanTarget> {
    let defaults = vec![
        ScanTarget { name: "DiscordMain".into(), url: "https://discord.com".into(), group: "discord" },
        ScanTarget { name: "DiscordGateway".into(), url: "https://gateway.discord.gg".into(), group: "discord" },
        ScanTarget { name: "DiscordCDN".into(), url: "https://cdn.discordapp.com".into(), group: "discord" },
        ScanTarget { name: "YouTubeWeb".into(), url: "https://www.youtube.com".into(), group: "youtube" },
        ScanTarget { name: "YouTubeShort".into(), url: "https://youtu.be".into(), group: "youtube" },
        ScanTarget { name: "YouTubeImage".into(), url: "https://i.ytimg.com".into(), group: "youtube" },
    ];

    let Some(dir) = zapret_dir else {
        return defaults;
    };
    let targets_path = dir.join("utils").join("targets.txt");
    let Ok(text) = fs::read_to_string(targets_path) else {
        return defaults;
    };

    let mut list = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            let name = k.trim().to_string();
            let val = v.trim().trim_matches('"').to_string();
            let low = name.to_lowercase();
            // Focus on Discord and YouTube endpoints so unblocked sites don't skew strategy ranking
            if (val.starts_with("https://") || val.starts_with("http://"))
                && (low.contains("discord") || low.contains("youtube"))
                && !val.contains("googlevideo.com")
            {
                let group = if low.contains("discord") { "discord" } else { "youtube" };
                list.push(ScanTarget { name, url: val, group });
            }
        }
    }
    if list.is_empty() { defaults } else { list }
}

pub fn load_quick_check_targets() -> Vec<ScanTarget> {
    vec![
        ScanTarget { name: "Discord".into(), url: "https://discord.com".into(), group: "discord" },
        ScanTarget { name: "Discord Gateway".into(), url: "https://gateway.discord.gg".into(), group: "discord" },
        ScanTarget { name: "Discord CDN".into(), url: "https://cdn.discordapp.com".into(), group: "discord" },
        ScanTarget { name: "YouTube".into(), url: "https://www.youtube.com".into(), group: "youtube" },
        ScanTarget { name: "YouTube Media".into(), url: "https://i.ytimg.com".into(), group: "youtube" },
        ScanTarget { name: "Cloudflare".into(), url: "https://www.cloudflare.com".into(), group: "cloudflare" },
    ]
}

pub fn benchmark_detailed(targets: &[ScanTarget]) -> Vec<(String, Option<f64>)> {
    let total = targets.len();
    if total == 0 {
        return Vec::new();
    }

    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_millis(4000))
        .connect_timeout(Duration::from_millis(3000))
        .http1_only()
        .tcp_nodelay(true)
        .danger_accept_invalid_certs(true)
        .redirect(reqwest::redirect::Policy::none())
        .user_agent("Mozilla/5.0")
        .build()
        .ok();

    let Some(client) = client else {
        return targets.iter().map(|t| (t.name.clone(), None)).collect();
    };

    let results: std::sync::Mutex<Vec<(usize, String, Option<f64>)>> =
        std::sync::Mutex::new(Vec::with_capacity(total));

    std::thread::scope(|s| {
        for (idx, t) in targets.iter().enumerate() {
            let client = &client;
            let results = &results;
            s.spawn(move || {
                let start = Instant::now();
                let ms = match client.get(&t.url).send() {
                    Ok(resp) if resp.status().as_u16() < 500 => {
                        Some(start.elapsed().as_secs_f64() * 1000.0)
                    }
                    _ => None,
                };
                if let Ok(mut guard) = results.lock() {
                    guard.push((idx, t.name.clone(), ms));
                }
            });
        }
    });

    let mut out = results.into_inner().unwrap_or_default();
    out.sort_by_key(|(idx, _, _)| *idx);
    out.into_iter().map(|(_, name, ms)| (name, ms)).collect()
}

pub fn benchmark_current_connection(targets: &[ScanTarget]) -> (usize, usize, Option<f64>) {
    let total = targets.len();
    if total == 0 {
        return (0, 0, None);
    }
    let detailed = benchmark_detailed(targets);
    let vals: Vec<f64> = detailed.into_iter().filter_map(|(_, ms)| ms).collect();
    let passed = vals.len();
    let avg = if passed > 0 {
        Some(vals.iter().sum::<f64>() / passed as f64)
    } else {
        None
    };
    (passed, total, avg)
}

pub fn scan_all_strategies(
    zapret_dir: &Path,
    tx: &Sender<ScanEvent>,
    cancel_flag: &Arc<AtomicBool>,
) {
    let bats = list_strategies(zapret_dir);
    let targets = load_scan_targets(Some(zapret_dir));
    let total_bats = bats.len();
    let mut results = Vec::new();

    for (idx, bat) in bats.iter().enumerate() {
        if cancel_flag.load(Ordering::Relaxed) {
            break;
        }
        let name = bat
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();

        let testing = StrategyResult {
            name: name.clone(),
            status: StrategyStatus::Testing,
            passed: 0,
            total: targets.len(),
            avg_ping_ms: None,
            error_msg: String::new(),
        };
        let _ = tx.send(ScanEvent::Progress {
            current: idx,
            total: total_bats,
            result: testing,
        });

        let res = match start_zapret(zapret_dir, &name) {
            Ok((_child, _)) => {
                std::thread::sleep(Duration::from_millis(700));
                if !is_winws_running() {
                    StrategyResult {
                        name: name.clone(),
                        status: StrategyStatus::Error,
                        passed: 0,
                        total: targets.len(),
                        avg_ping_ms: None,
                        error_msg: "winws.exe остановился после запуска".to_string(),
                    }
                } else {
                    let (passed, total, avg_ms) = benchmark_current_connection(&targets);
                    let status = if passed == total && total > 0 {
                        StrategyStatus::Ok
                    } else if passed > 0 {
                        StrategyStatus::Partial
                    } else {
                        StrategyStatus::Failed
                    };
                    StrategyResult {
                        name: name.clone(),
                        status,
                        passed,
                        total,
                        avg_ping_ms: avg_ms,
                        error_msg: String::new(),
                    }
                }
            }
            Err(err) => StrategyResult {
                name: name.clone(),
                status: StrategyStatus::Error,
                passed: 0,
                total: targets.len(),
                avg_ping_ms: None,
                error_msg: err,
            },
        };

        let _ = tx.send(ScanEvent::Progress {
            current: idx + 1,
            total: total_bats,
            result: res.clone(),
        });
        results.push(res);
    }

    results.sort_by(|a, b| {
        b.passed.cmp(&a.passed).then_with(|| {
            let pa = a.avg_ping_ms.unwrap_or(999_999.0);
            let pb = b.avg_ping_ms.unwrap_or(999_999.0);
            pa.partial_cmp(&pb).unwrap_or(std::cmp::Ordering::Equal)
        })
    });

    let _ = tx.send(ScanEvent::Finished(results));
}

pub fn is_autostart_enabled() -> bool {
    Command::new("schtasks")
        .args(["/query", "/tn", TASK_NAME])
        .creation_flags(CREATE_NO_WINDOW)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

pub fn set_autostart(enabled: bool) -> Result<String, String> {
    if enabled {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let tr = format!("\"{}\" --minimized", exe.display());
        let out = Command::new("schtasks")
            .args([
                "/create",
                "/tn",
                TASK_NAME,
                "/tr",
                &tr,
                "/sc",
                "onlogon",
                "/rl",
                "highest",
                "/f",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| e.to_string())?;
        if out.status.success() {
            Ok("Автозапуск включён".to_string())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
        }
    } else {
        let _ = Command::new("schtasks")
            .args(["/delete", "/tn", TASK_NAME, "/f"])
            .creation_flags(CREATE_NO_WINDOW)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        Ok("Автозапуск отключён".to_string())
    }
}

pub fn download_latest_zapret() -> Result<PathBuf, String> {
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(60))
        .user_agent("zapret-control/1.0")
        .build()
        .map_err(|e| e.to_string())?;

    let release_text = client
        .get(ZAPRET_RELEASE_API)
        .send()
        .and_then(|r| r.error_for_status())
        .and_then(|r| r.text())
        .map_err(|e| format!("Ошибка запроса релиза GitHub: {e}"))?;
    let release: serde_json::Value = serde_json::from_str(&release_text)
        .map_err(|e| format!("Ошибка разбора ответа GitHub: {e}"))?;

    let assets = release["assets"]
        .as_array()
        .ok_or_else(|| "Не найдены файлы в релизе GitHub".to_string())?;
    let zip_url = assets
        .iter()
        .find_map(|a| {
            let name = a["name"].as_str()?;
            if name.ends_with(".zip") {
                a["browser_download_url"].as_str().map(|s| s.to_string())
            } else {
                None
            }
        })
        .ok_or_else(|| "Не найден .zip архив в последнем релизе".to_string())?;

    let bytes = client
        .get(&zip_url)
        .send()
        .and_then(|r| r.error_for_status())
        .and_then(|r| r.bytes())
        .map_err(|e| format!("Ошибка скачивания архива: {e}"))?;

    let target_root = get_app_base_dir().join("zapret");
    fs::create_dir_all(&target_root).map_err(|e| format!("Не удалось создать папку: {e}"))?;

    let reader = std::io::Cursor::new(bytes);
    let mut archive = zip::ZipArchive::new(reader).map_err(|e| format!("Ошибка чтения ZIP: {e}"))?;
    archive
        .extract(&target_root)
        .map_err(|e| format!("Ошибка распаковки ZIP: {e}"))?;

    find_zapret_dir(None)
        .ok_or_else(|| "Архив распакован, но bin\\winws.exe не найден".to_string())
}
