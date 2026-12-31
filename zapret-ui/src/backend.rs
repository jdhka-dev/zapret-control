mod checks;
mod updates;

pub use checks::*;
pub use updates::*;

use std::collections::HashMap;
use std::fs;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sysinfo::{ProcessesToUpdate, System};

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const DISPLAY_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const CREATE_NO_WINDOW: u32 = 0x08000000;
const CONFIG_FILENAME: &str = "zapret_gui_config.json";
const TASK_NAME: &str = "ZapretControlRust";
const IPSET_UPDATE_URL: &str =
    "https://raw.githubusercontent.com/Flowseal/zapret-discord-youtube/refs/heads/main/.service/ipset-service.txt";
const ZAPRET_RELEASE_API: &str =
    "https://api.github.com/repos/Flowseal/zapret-discord-youtube/releases/latest";
const SELF_RELEASE_API: &str =
    "https://api.github.com/repos/jdhka-dev/zapret-control/releases/latest";
const SELF_RELEASE_REDIRECT_URL: &str =
    "https://github.com/jdhka-dev/zapret-control/releases/latest";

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
#[serde(default)]
pub struct CachedScanResult {
    pub status: String,
    pub passed: usize,
    pub total: usize,
    pub avg_ping_ms: Option<f64>,
    pub discord_ok: Option<bool>,
    pub youtube_ok: Option<bool>,
    pub error_msg: String,
}

impl Default for CachedScanResult {
    fn default() -> Self {
        Self {
            status: "pending".to_string(),
            passed: 0,
            total: 0,
            avg_ping_ms: None,
            discord_ok: None,
            youtube_ok: None,
            error_msg: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub zapret_dir: String,
    pub last_strategy: String,
    pub compact: bool,
    pub notifications: bool,
    pub accent: usize,
    pub minimize_to_tray: bool,
    pub auto_start_zapret: bool,
    pub watchdog_enabled: bool,
    pub unlock_all_sites_applied: bool,
    pub scan_results: HashMap<String, CachedScanResult>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            zapret_dir: String::new(),
            last_strategy: "general.bat".to_string(),
            compact: false,
            notifications: true,
            accent: 0,
            minimize_to_tray: true,
            auto_start_zapret: false,
            watchdog_enabled: false,
            unlock_all_sites_applied: false,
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
    pub discord_ok: Option<bool>,
    pub youtube_ok: Option<bool>,
    pub error_msg: String,
}

pub enum ScanEvent {
    Progress {
        current: usize,
        total: usize,
        result: StrategyResult,
    },
    Finished {
        results: Vec<StrategyResult>,
        cancelled: bool,
    },
}

fn natural_version_tokens(s: &str) -> Vec<(bool, u64, String)> {
    let mut tokens = Vec::new();
    let mut buf = String::new();
    let mut is_num: Option<bool> = None;

    for ch in s.chars() {
        let d = ch.is_ascii_digit();
        match is_num {
            Some(prev) if prev == d => buf.push(ch),
            Some(prev) => {
                if prev {
                    tokens.push((true, buf.parse::<u64>().unwrap_or(0), String::new()));
                } else {
                    tokens.push((false, 0, buf.to_ascii_lowercase()));
                }
                buf.clear();
                buf.push(ch);
                is_num = Some(d);
            }
            None => {
                buf.push(ch);
                is_num = Some(d);
            }
        }
    }
    if let Some(prev) = is_num {
        if prev {
            tokens.push((true, buf.parse::<u64>().unwrap_or(0), String::new()));
        } else {
            tokens.push((false, 0, buf.to_ascii_lowercase()));
        }
    }
    tokens
}

fn compare_natural_desc(a: &Path, b: &Path) -> std::cmp::Ordering {
    let an = a.file_name().unwrap_or_default().to_string_lossy();
    let bn = b.file_name().unwrap_or_default().to_string_lossy();
    let ta = natural_version_tokens(&an);
    let tb = natural_version_tokens(&bn);
    for (xa, xb) in ta.iter().zip(tb.iter()) {
        let ord = match (xa.0, xb.0) {
            (true, true) => xb.1.cmp(&xa.1),
            (false, false) => xb.2.cmp(&xa.2),
            (true, false) => std::cmp::Ordering::Less,
            (false, true) => std::cmp::Ordering::Greater,
        };
        if ord != std::cmp::Ordering::Equal {
            return ord;
        }
    }
    tb.len().cmp(&ta.len())
}

pub fn get_app_base_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
}

pub fn has_winws_binary(dir: &Path) -> bool {
    let bin = dir.join("bin");
    bin.join("winws.exe").is_file() || bin.join("winws2.exe").is_file()
}

pub fn has_winws2_binary(dir: &Path) -> bool {
    dir.join("bin").join("winws2.exe").is_file()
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

    // Expand any `zapret` subdirectories, checking newest version directories first
    let mut expanded = Vec::new();
    for dir in candidates {
        expanded.push(dir.clone());
        if dir.is_dir() {
            if let Ok(entries) = fs::read_dir(&dir) {
                let mut subdirs: Vec<PathBuf> = entries
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| p.is_dir())
                    .collect();
                subdirs.sort_by(|a, b| compare_natural_desc(a, b));
                expanded.extend(subdirs);
            }
        }
    }

    // Pass 1: strictly prefer Zapret 2 (winws2.exe) over Zapret 1
    for p in &expanded {
        if has_winws2_binary(p) {
            let clean = p
                .to_string_lossy()
                .strip_prefix(r"\\?\")
                .map(PathBuf::from)
                .unwrap_or_else(|| p.clone());
            return Some(clean);
        }
    }

    // Pass 2: fallback to Zapret 1 (winws.exe) if Zapret 2 is not yet installed
    for p in expanded {
        if has_winws_binary(&p) {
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

const DEFAULT_EXTRA_BLOCKED_DOMAINS: &[&str] = &[
    "ultimaker.com",
    "ultimaker.io",
    "chatgpt.com",
    "openai.com",
    "claude.ai",
    "anthropic.com",
    "gemini.google.com",
    "canva.com",
    "figma.com",
    "notion.so",
    "spotify.com",
    "twitch.tv",
    "x.com",
    "twitter.com",
    "instagram.com",
    "facebook.com",
    "medium.com",
    "patreon.com",
    "rutracker.org",
    "nnmclub.to",
    "4pda.to",
    "mega.nz",
    "soundcloud.com",
    "linkedin.com",
    "flibusta.is",
    "itch.io",
    "nexusmods.com",
];

pub fn normalize_domain_input(raw: &str) -> Option<String> {
    let mut s = raw.trim();
    if s.is_empty() || s.starts_with('#') {
        return None;
    }
    if let Some((_, rest)) = s.split_once("://") {
        s = rest;
    }
    if let Some((host, _)) = s.split_once(['/', '?', '#']) {
        s = host;
    }
    if let Some((_, host)) = s.rsplit_once('@') {
        s = host;
    }
    if let Some((host, _port)) = s.split_once(':') {
        s = host;
    }
    let clean = s
        .trim_matches('.')
        .trim_start_matches("www.")
        .to_ascii_lowercase();
    if clean.len() < 3
        || !clean.contains('.')
        || clean.chars().any(|c| !(c.is_ascii_alphanumeric() || c == '.' || c == '-'))
    {
        return None;
    }
    Some(clean)
}

fn user_hostlist_path(zapret_dir: &Path) -> PathBuf {
    zapret_dir.join("lists").join("list-general-user.txt")
}

pub fn list_user_domains(zapret_dir: &Path) -> Vec<String> {
    let path = user_hostlist_path(zapret_dir);
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.eq_ignore_ascii_case("domain.example.abc") {
            continue;
        }
        let d = trimmed.to_ascii_lowercase();
        if !out.contains(&d) {
            out.push(d);
        }
    }
    out
}

pub fn add_user_domain(zapret_dir: &Path, input: &str) -> Result<(String, bool), String> {
    let domain = normalize_domain_input(input)
        .ok_or_else(|| "Введите корректный домен или ссылку (например https://ultimaker.com/...)".to_string())?;
    let lists_dir = zapret_dir.join("lists");
    fs::create_dir_all(&lists_dir).map_err(|e| e.to_string())?;
    let path = user_hostlist_path(zapret_dir);
    let existing = fs::read_to_string(&path).unwrap_or_default();
    let mut lines: Vec<String> = existing.lines().map(|l| l.to_string()).collect();

    if lines
        .iter()
        .any(|l| l.trim().eq_ignore_ascii_case(&domain))
    {
        return Ok((domain, false));
    }

    if lines.is_empty() {
        lines.push("# Never leave this file empty".to_string());
    }
    lines.push(domain.clone());
    let mut content = lines.join("\n");
    content.push('\n');
    fs::write(&path, content).map_err(|e| format!("Не удалось записать list-general-user.txt: {e}"))?;
    Ok((domain, true))
}

pub fn remove_user_domain(zapret_dir: &Path, domain: &str) -> Result<bool, String> {
    let path = user_hostlist_path(zapret_dir);
    let Ok(existing) = fs::read_to_string(&path) else {
        return Ok(false);
    };
    let target = domain.trim().to_ascii_lowercase();
    let mut removed = false;
    let mut kept: Vec<String> = Vec::new();
    for line in existing.lines() {
        if line.trim().to_ascii_lowercase() == target {
            removed = true;
        } else {
            kept.push(line.to_string());
        }
    }
    if !removed {
        return Ok(false);
    }
    let has_entry = kept
        .iter()
        .any(|l| !l.trim().is_empty() && !l.trim().starts_with('#'));
    if !has_entry {
        kept.push("domain.example.abc".to_string());
    }
    let mut content = kept.join("\n");
    content.push('\n');
    fs::write(&path, content).map_err(|e| format!("Не удалось обновить list-general-user.txt: {e}"))?;
    Ok(true)
}

pub fn ensure_all_blocked_sites_enabled(zapret_dir: &Path) -> Result<bool, String> {
    let mut changed = false;
    for domain in DEFAULT_EXTRA_BLOCKED_DOMAINS {
        if let Ok((_, added)) = add_user_domain(zapret_dir, domain) {
            if added {
                changed = true;
            }
        }
    }
    if get_ipset_mode(zapret_dir) != IpsetMode::Any {
        set_ipset_mode(zapret_dir, IpsetMode::Any)?;
        changed = true;
    }
    Ok(changed)
}

const RUST_GAME_DOMAINS: &[&str] = &[
    "facepunch.com",
    "rust.facepunch.com",
    "easy.ac",
    "easyanticheat.net",
    "eac-cdn.com",
    "epicgames.com",
];

pub fn apply_rust_game_fix(zapret_dir: &Path) -> Result<usize, String> {
    let (_, tcp_range, udp_range) = get_game_filter(zapret_dir);
    set_game_filter(zapret_dir, GameFilterMode::All, &tcp_range, &udp_range);

    let mut added_count = 0usize;
    for domain in RUST_GAME_DOMAINS {
        if let Ok((_, added)) = add_user_domain(zapret_dir, domain) {
            if added {
                added_count += 1;
            }
        }
    }

    if get_ipset_mode(zapret_dir) != IpsetMode::Any {
        set_ipset_mode(zapret_dir, IpsetMode::Any)?;
    }

    Ok(added_count)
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

fn unescape_batch_carets(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    let mut in_quotes = false;

    while let Some(ch) = chars.next() {
        if ch == '"' {
            in_quotes = !in_quotes;
            out.push(ch);
        } else if ch == '^' {
            if let Some(&next) = chars.peek() {
                if !in_quotes || next == '!' {
                    chars.next();
                    out.push(next);
                } else {
                    out.push(ch);
                }
            } else {
                out.push(ch);
            }
        } else {
            out.push(ch);
        }
    }
    out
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

fn get_youtube_ws_vars(zapret_dir: &Path) -> (String, String) {
    let lua_dir = zapret_dir.join("lua");
    if !lua_dir.join("wssize-compensate.lua").is_file() {
        return (String::new(), String::new());
    }

    let flag = zapret_dir.join("utils").join("youtube_ws.enabled");
    let mut mode = if flag.is_file() {
        String::new()
    } else {
        "ws-disorder".to_string()
    };

    if let Ok(text) = fs::read_to_string(&flag) {
        for raw in text.lines() {
            let line = raw.trim();
            if let Some((k, v)) = line.split_once('=') {
                if k.trim().eq_ignore_ascii_case("mode") {
                    mode = v.trim().to_ascii_lowercase();
                }
            }
        }
    }

    let (actions, extra) = match mode.as_str() {
        "disabled" => return (String::new(), String::new()),
        "ws-fake" => (
            "--lua-desync=fake:blob=gz:tcp_seq=-10000:tcp_ack=-66000:ip_id=zero:repeats=5 --lua-desync=multidisorder:pos=1,midsld:ip_id=zero",
            " --blob=gz:0x00000000",
        ),
        "ws-disorder2" => (
            "--lua-desync=multidisorder:pos=1,sld+2,midsld+2,endhost-3:ip_id=zero",
            "",
        ),
        _ => ("--lua-desync=multidisorder:pos=1,midsld-1:ip_id=zero", ""),
    };

    let comp = lua_dir.join("wssize-compensate.lua");
    let retry = lua_dir.join("wssize-retry.lua");
    let options = format!(
        "--wf-tcp-empty=1 --ipcache-hostname=1 --lua-init=@\"{}\" --lua-init=@\"{}\"{}",
        comp.display(),
        retry.display(),
        extra
    );
    let profile = format!(
        "--name=GooglevideoWS --filter-tcp=443 --hostlist-domains=googlevideo.com --payload=all --in-range=-s1 --lua-desync=wssize_first_retry --lua-desync=wssize_compensate --in-range=x --lua-desync=wssize:wsize=1:scale=1 --payload=tls_client_hello {actions} --new"
    );
    (options, profile)
}

pub fn parse_bat_args(zapret_dir: &Path, bat_path: &Path) -> Result<(PathBuf, Vec<String>), String> {
    let raw = fs::read_to_string(bat_path).map_err(|e| format!("Не удалось прочитать файл: {e}"))?;

    let mut joined = String::new();
    let mut capturing = false;
    for raw_line in raw.lines() {
        let trimmed = raw_line.trim();
        let low_trim = trimmed.to_ascii_lowercase();
        if trimmed.is_empty() || trimmed.starts_with("::") || low_trim.starts_with("rem ") || low_trim == "rem" {
            continue;
        }
        if !capturing {
            if low_trim.contains("winws.exe") || low_trim.contains("winws2.exe") {
                capturing = true;
            } else {
                continue;
            }
        }
        let has_cont = trimmed.ends_with('^');
        let piece = if has_cont {
            trimmed[..trimmed.len() - 1].trim_end()
        } else {
            trimmed
        };
        if !joined.is_empty() {
            joined.push(' ');
        }
        joined.push_str(piece);
        if !has_cont {
            break;
        }
    }

    if !capturing {
        return Err(format!("Команда winws.exe не найдена в {:?}", bat_path.file_name()));
    }

    let low_line = joined.to_ascii_lowercase();
    let exe_name = if low_line.contains("winws2.exe") {
        "winws2.exe"
    } else {
        "winws.exe"
    };

    let marker_idx = low_line
        .find(exe_name)
        .ok_or_else(|| "Не удалось разобрать строку запуска".to_string())?;
    let mut after = &joined[marker_idx + exe_name.len()..];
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
    let lua_str = format!("{}\\", zapret_dir.join("lua").display());
    let (yt_opts, yt_prof) = get_youtube_ws_vars(zapret_dir);

    let expanded = after
        .replace("%BIN%", &bin_str)
        .replace("%LISTS%", &lists_str)
        .replace("%LUA%", &lua_str)
        .replace("%GameFilter%", gf)
        .replace("%GameFilterTCP%", gf_tcp)
        .replace("%GameFilterUDP%", gf_udp)
        .replace("%YoutubeWSOptions%", &yt_opts)
        .replace("%YoutubeWSProfile%", &yt_prof);

    let unescaped = unescape_batch_carets(expanded.trim());
    let args = split_windows_args(unescaped.trim());
    let exe_path = zapret_dir.join("bin").join(exe_name);
    Ok((exe_path, args))
}

static PROCESS_SYS: OnceLock<Mutex<System>> = OnceLock::new();

pub fn is_winws_running() -> bool {
    let lock = PROCESS_SYS.get_or_init(|| Mutex::new(System::new()));
    let Ok(mut sys) = lock.lock() else {
        return false;
    };
    sys.refresh_processes(ProcessesToUpdate::All, true);
    sys.processes().values().any(|p| {
        let name = p.name().to_string_lossy().to_lowercase();
        name == "winws.exe" || name == "winws2.exe"
    })
}

pub fn is_another_instance_running() -> bool {
    let self_pid = std::process::id();
    let mut sys = System::new();
    sys.refresh_processes(ProcessesToUpdate::All, true);
    sys.processes().iter().any(|(pid, p)| {
        pid.as_u32() != self_pid
            && p.name()
                .to_string_lossy()
                .eq_ignore_ascii_case("zapret-control.exe")
    })
}

fn stop_zapret_internal(unload_driver: bool) -> Result<String, String> {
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
    let lock = PROCESS_SYS.get_or_init(|| Mutex::new(System::new()));
    if let Ok(mut sys) = lock.lock() {
        sys.refresh_processes(ProcessesToUpdate::All, true);
        for proc in sys.processes().values() {
            let name = proc.name().to_string_lossy().to_lowercase();
            if name == "winws.exe" || name == "winws2.exe" {
                proc.kill();
            }
        }
    }

    let start_wait = Instant::now();
    while is_winws_running() && start_wait.elapsed() < Duration::from_millis(2000) {
        std::thread::sleep(Duration::from_millis(80));
    }

    if unload_driver {
        // Unload WinDivert only on full stop/exit; unloading between strategy switches causes
        // "The object is referenced by other objects so cannot be deleted" (STOP_PENDING race).
        for drv in ["WinDivert", "WinDivert14"] {
            let _ = Command::new("sc")
                .args(["stop", drv])
                .creation_flags(CREATE_NO_WINDOW)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    }

    if is_winws_running() {
        Err("Не удалось остановить winws.exe (нужны права администратора)".to_string())
    } else {
        Ok("Запрет остановлен".to_string())
    }
}

pub fn stop_zapret() -> Result<String, String> {
    stop_zapret_internal(true)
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
    let _ = stop_zapret_internal(false);

    let (exe_path, args) = parse_bat_args(zapret_dir, &target_bat)?;
    if !exe_path.is_file() {
        return Err(format!("Файл не найден: {}", exe_path.display()));
    }

    // Strategies like general (ALT3).bat use --dpi-desync-fooling=ts which requires Windows TCP timestamps
    if args.iter().any(|a| a.contains("fooling=ts") || a.contains(":ts")) {
        let _ = Command::new("netsh")
            .args(["interface", "tcp", "set", "global", "timestamps=enabled"])
            .creation_flags(CREATE_NO_WINDOW)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }

    let err_log_path = std::env::temp_dir().join("zapret_winws_err.log");
    let retry_delays = [500u64, 800, 1200, 0];
    for (attempt, delay_ms) in retry_delays.iter().enumerate() {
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
            let low = details.to_ascii_lowercase();
            let is_driver_busy = low.contains("cannot be deleted")
                || low.contains("error opening filter")
                || low.contains("access is denied");
            if *delay_ms > 0 && (is_driver_busy || (attempt == 0 && details.is_empty())) {
                std::thread::sleep(Duration::from_millis(*delay_ms));
                continue;
            }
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

        return Ok((child, chosen_name));
    }

    Err("Не удалось запустить winws.exe после повторной попытки".to_string())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_bat_args_fake_tls_auto_and_cyrillic() {
        let tmp = std::env::temp_dir().join("zapret_control_unit_test_bat");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(tmp.join("bin")).unwrap();
        fs::create_dir_all(tmp.join("lists")).unwrap();
        fs::create_dir_all(tmp.join("utils")).unwrap();

        let bat = tmp.join("general (FAKE TLS AUTO).bat");
        let content = "\
@echo off\r\n\
:: comment referencing winws.exe should be ignored\r\n\
rem another comment with winws.exe\r\n\
set \"BIN=%~dp0bin\\\"\r\n\
set \"LISTS=%~dp0lists\\\"\r\n\
start \"запрет: тест\" /min \"%BIN%winws.exe\" --wf-tcp=80,443,%GameFilterTCP% ^\r\n\
--filter-tcp=443 --hostlist=\"%LISTS%list-general.txt\" --dpi-desync-fake-tls=0x00000000 --dpi-desync-fake-tls=^!\r\n";
        fs::write(&bat, content).unwrap();

        let (exe, args) = parse_bat_args(&tmp, &bat).unwrap();
        assert_eq!(exe, tmp.join("bin").join("winws.exe"));
        assert!(args.contains(&"--wf-tcp=80,443,12".to_string()));
        assert!(args.contains(&"--dpi-desync-fake-tls=!".to_string()), "got args: {:?}", args);
        assert!(!args.iter().any(|a| a.contains("^!")), "caret left unescaped: {:?}", args);

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_parse_bat_args_winws2_blank_lines_and_lua() {
        let tmp = std::env::temp_dir().join("zapret_control_unit_test_winws2");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(tmp.join("bin")).unwrap();
        fs::create_dir_all(tmp.join("lists")).unwrap();
        fs::create_dir_all(tmp.join("lua")).unwrap();
        fs::create_dir_all(tmp.join("utils")).unwrap();
        fs::write(tmp.join("bin").join("winws2.exe"), b"").unwrap();
        fs::write(tmp.join("lua").join("wssize-compensate.lua"), b"").unwrap();
        fs::write(tmp.join("lua").join("wssize-retry.lua"), b"").unwrap();

        let bat = tmp.join("general.bat");
        let content = "\
@echo off\r\n\
set \"BIN=%~dp0bin\\\"\r\n\
set \"LISTS=%~dp0lists\\\"\r\n\
set \"LUA=%~dp0lua\\\"\r\n\
start \"zapret: %~n0\" /min \"%BIN%winws2.exe\" --wf-tcp-out=80,443,%GameFilterTCP% %YoutubeWSOptions% ^\r\n\
\r\n\
--lua-init=@\"%LUA%blobs.lua\" ^\r\n\
%YoutubeWSProfile% ^\r\n\
--name=\"Domain\" --filter-tcp=443\r\n";
        fs::write(&bat, content).unwrap();

        assert!(has_winws_binary(&tmp));
        let (exe, args) = parse_bat_args(&tmp, &bat).unwrap();
        assert_eq!(exe, tmp.join("bin").join("winws2.exe"));
        assert!(args.iter().any(|a| a == "--wf-tcp-empty=1"), "missing YoutubeWSOptions: {:?}", args);
        assert!(args.iter().any(|a| a.starts_with("--lua-init=@") && a.contains("blobs.lua")), "missing lua blobs: {:?}", args);
        assert!(args.iter().any(|a| a == "--name=GooglevideoWS"), "missing YoutubeWSProfile: {:?}", args);
        assert!(args.iter().any(|a| a == "--name=Domain"), "missing Domain profile after blank line: {:?}", args);

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_parse_semver() {
        assert_eq!(parse_semver("v1.0.1"), Some((1, 0, 1, 0)));
        assert_eq!(parse_semver("1.0.4.5"), Some((1, 0, 4, 5)));
        assert_eq!(parse_semver("1.10.4"), Some((1, 10, 4, 0)));
        assert!(parse_semver("v1.0.4.5").unwrap() > parse_semver("v1.0.4").unwrap());
        assert!(parse_semver("v1.10.0").unwrap() > parse_semver("1.2.9").unwrap());
        assert!(parse_semver("v1.0.1").unwrap() > parse_semver("1.0.0").unwrap());
    }

    #[test]
    fn test_natural_version_sort_desc() {
        let a = PathBuf::from("zapret-discord-youtube-1.10.4");
        let b = PathBuf::from("zapret-discord-youtube-1.10.5");
        let c = PathBuf::from("zapret-discord-youtube-1.9.9");
        let mut items = vec![c.clone(), a.clone(), b.clone()];
        items.sort_by(|x, y| compare_natural_desc(x, y));
        assert_eq!(items, vec![b, a, c]);
    }

    #[test]
    fn test_parse_tag_from_release_location() {
        assert_eq!(
            parse_tag_from_release_location("https://github.com/jdhka-dev/zapret-control/releases/tag/v1.0.5"),
            Some("v1.0.5".to_string())
        );
        assert_eq!(
            parse_tag_from_release_location("https://github.com/jdhka-dev/zapret-control/releases/tag/v1.0.4.5/"),
            Some("v1.0.4.5".to_string())
        );
    }

    #[test]
    fn test_normalize_and_user_domains() {
        assert_eq!(
            normalize_domain_input("https://ultimaker.com/software/ultimaker-cura/"),
            Some("ultimaker.com".to_string())
        );
        assert_eq!(
            normalize_domain_input("http://www.Example.COM:8443/path?a=1"),
            Some("example.com".to_string())
        );
        assert_eq!(normalize_domain_input("   "), None);

        let tmp = std::env::temp_dir().join("zapret_control_unit_test_domains");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(tmp.join("lists")).unwrap();

        let (d, added) = add_user_domain(&tmp, "https://ultimaker.com/software/ultimaker-cura/").unwrap();
        assert_eq!(d, "ultimaker.com");
        assert!(added);

        let (_, added_dup) = add_user_domain(&tmp, "ultimaker.com").unwrap();
        assert!(!added_dup);
        assert_eq!(list_user_domains(&tmp), vec!["ultimaker.com".to_string()]);

        assert!(remove_user_domain(&tmp, "ultimaker.com").unwrap());
        assert!(list_user_domains(&tmp).is_empty());

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_has_winws2_binary_distinguishes_zapret1_and_2() {
        let tmp = std::env::temp_dir().join("zapret_control_unit_test_w2_detect");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(tmp.join("bin")).unwrap();
        fs::write(tmp.join("bin").join("winws.exe"), b"").unwrap();
        assert!(has_winws_binary(&tmp));
        assert!(!has_winws2_binary(&tmp));

        fs::write(tmp.join("bin").join("winws2.exe"), b"").unwrap();
        assert!(has_winws2_binary(&tmp));
        let _ = fs::remove_dir_all(&tmp);
    }
}
