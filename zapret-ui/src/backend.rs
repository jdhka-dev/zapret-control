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
        .no_proxy()
        .http1_only()
        .tcp_nodelay(true)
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

pub fn benchmark_with_groups(
    targets: &[ScanTarget],
) -> (usize, usize, Option<f64>, Option<bool>, Option<bool>) {
    let total = targets.len();
    if total == 0 {
        return (0, 0, None, None, None);
    }
    let detailed = benchmark_detailed(targets);
    let mut vals = Vec::new();
    let mut ds_total = 0usize;
    let mut ds_pass = 0usize;
    let mut yt_total = 0usize;
    let mut yt_pass = 0usize;

    for (target, (_, ms)) in targets.iter().zip(detailed.iter()) {
        if target.group == "discord" {
            ds_total += 1;
            if ms.is_some() {
                ds_pass += 1;
            }
        } else if target.group == "youtube" {
            yt_total += 1;
            if ms.is_some() {
                yt_pass += 1;
            }
        }
        if let Some(v) = ms {
            vals.push(*v);
        }
    }

    let passed = vals.len();
    let avg = if passed > 0 {
        Some(vals.iter().sum::<f64>() / passed as f64)
    } else {
        None
    };
    let discord_ok = if ds_total > 0 { Some(ds_pass > 0) } else { None };
    let youtube_ok = if yt_total > 0 { Some(yt_pass > 0) } else { None };
    (passed, total, avg, discord_ok, youtube_ok)
}

#[allow(dead_code)]
pub fn benchmark_current_connection(targets: &[ScanTarget]) -> (usize, usize, Option<f64>) {
    let (passed, total, avg, _, _) = benchmark_with_groups(targets);
    (passed, total, avg)
}

pub fn detect_conflicts() -> Vec<String> {
    let mut conflicts = Vec::new();

    // 1. Check running goodbyedpi.exe
    let lock = PROCESS_SYS.get_or_init(|| Mutex::new(System::new()));
    if let Ok(mut sys) = lock.lock() {
        sys.refresh_processes(ProcessesToUpdate::All, true);
        if sys.processes().values().any(|p| {
            p.name()
                .to_string_lossy()
                .to_ascii_lowercase()
                .contains("goodbyedpi")
        }) {
            conflicts.push("Запущен GoodbyeDPI — возможен конфликт с драйвером WinDivert".to_string());
        }
    }

    // 2. Check Windows services GoodbyeDPI / zapret
    for (svc, label) in [
        ("GoodbyeDPI", "Установлена и запущена служба GoodbyeDPI"),
        ("zapret", "Запущена системная служба zapret (может мешать переключению стратегий)"),
    ] {
        if let Ok(out) = Command::new("sc")
            .args(["query", svc])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
        {
            let stdout = String::from_utf8_lossy(&out.stdout);
            if stdout.contains("RUNNING") {
                conflicts.push(label.to_string());
            }
        }
    }

    // 3. Check Windows system proxy
    if let Ok(out) = Command::new("reg")
        .args([
            "query",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings",
            "/v",
            "ProxyEnable",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    {
        let stdout = String::from_utf8_lossy(&out.stdout);
        if stdout.contains("0x1") {
            conflicts.push("Включён системный прокси Windows — трафик может идти в обход Zapret".to_string());
        }
    }

    conflicts
}

pub fn test_single_domain(raw_input: &str) -> Result<(String, f64), String> {
    let domain = normalize_domain_input(raw_input)
        .ok_or_else(|| "Введите корректный домен (например ultimaker.com)".to_string())?;
    let url = format!("https://{domain}");
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_millis(4500))
        .connect_timeout(Duration::from_millis(3000))
        .no_proxy()
        .http1_only()
        .tcp_nodelay(true)
        .redirect(reqwest::redirect::Policy::none())
        .user_agent("Mozilla/5.0")
        .build()
        .map_err(|e| e.to_string())?;

    let start = Instant::now();
    match client.get(&url).send() {
        Ok(resp) if resp.status().as_u16() < 500 => {
            Ok((domain, start.elapsed().as_secs_f64() * 1000.0))
        }
        Ok(resp) => Err(format!("{domain}: HTTP {}", resp.status().as_u16())),
        Err(e) => Err(format!("{domain}: нет ответа ({e})")),
    }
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
    let mut cancelled = false;

    for (idx, bat) in bats.iter().enumerate() {
        if cancel_flag.load(Ordering::Relaxed) {
            cancelled = true;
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
            discord_ok: None,
            youtube_ok: None,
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
                if cancel_flag.load(Ordering::Relaxed) {
                    cancelled = true;
                    break;
                }
                if !is_winws_running() {
                    StrategyResult {
                        name: name.clone(),
                        status: StrategyStatus::Error,
                        passed: 0,
                        total: targets.len(),
                        avg_ping_ms: None,
                        discord_ok: None,
                        youtube_ok: None,
                        error_msg: "winws.exe остановился после запуска".to_string(),
                    }
                } else {
                    let detailed = benchmark_detailed(&targets);
                    let mut vals = Vec::new();
                    let mut ds_total = 0usize;
                    let mut ds_pass = 0usize;
                    let mut yt_total = 0usize;
                    let mut yt_pass = 0usize;
                    let mut failed_names = Vec::new();

                    for (target, (t_name, ms)) in targets.iter().zip(detailed.iter()) {
                        if target.group == "discord" {
                            ds_total += 1;
                            if ms.is_some() {
                                ds_pass += 1;
                            }
                        } else if target.group == "youtube" {
                            yt_total += 1;
                            if ms.is_some() {
                                yt_pass += 1;
                            }
                        }
                        if let Some(v) = ms {
                            vals.push(*v);
                        } else {
                            failed_names.push(t_name.clone());
                        }
                    }

                    let passed = vals.len();
                    let total = targets.len();
                    let avg_ms = if passed > 0 {
                        Some(vals.iter().sum::<f64>() / passed as f64)
                    } else {
                        None
                    };
                    let discord_ok = if ds_total > 0 { Some(ds_pass > 0) } else { None };
                    let youtube_ok = if yt_total > 0 { Some(yt_pass > 0) } else { None };

                    let status = if passed == total && total > 0 {
                        StrategyStatus::Ok
                    } else if passed > 0 {
                        StrategyStatus::Partial
                    } else {
                        StrategyStatus::Failed
                    };
                    let error_msg = if failed_names.is_empty() {
                        String::new()
                    } else {
                        format!("Не ответили: {}", failed_names.join(", "))
                    };
                    StrategyResult {
                        name: name.clone(),
                        status,
                        passed,
                        total,
                        avg_ping_ms: avg_ms,
                        discord_ok,
                        youtube_ok,
                        error_msg,
                    }
                }
            }
            Err(err) => StrategyResult {
                name: name.clone(),
                status: StrategyStatus::Error,
                passed: 0,
                total: targets.len(),
                avg_ping_ms: None,
                discord_ok: None,
                youtube_ok: None,
                error_msg: err,
            },
        };

        let _ = tx.send(ScanEvent::Progress {
            current: idx + 1,
            total: total_bats,
            result: res.clone(),
        });
        results.push(res);

        if cancel_flag.load(Ordering::Relaxed) {
            cancelled = true;
            break;
        }
    }

    results.sort_by(|a, b| {
        let a_both = matches!((a.discord_ok, a.youtube_ok), (Some(true), Some(true)));
        let b_both = matches!((b.discord_ok, b.youtube_ok), (Some(true), Some(true)));
        b_both
            .cmp(&a_both)
            .then_with(|| b.passed.cmp(&a.passed))
            .then_with(|| {
                let pa = a.avg_ping_ms.unwrap_or(999_999.0);
                let pb = b.avg_ping_ms.unwrap_or(999_999.0);
                pa.partial_cmp(&pb).unwrap_or(std::cmp::Ordering::Equal)
            })
    });

    let _ = tx.send(ScanEvent::Finished { results, cancelled });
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

fn is_allowed_github_url(url: &str) -> bool {
    url.starts_with("https://github.com/")
        || url.starts_with("https://objects.githubusercontent.com/")
        || url.starts_with("https://release-assets.githubusercontent.com/")
        || url.starts_with("https://api.github.com/")
}

fn verify_sha256_hex(bytes: &[u8], expected_hex: &str) -> Result<(), String> {
    let actual: String = Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if actual.eq_ignore_ascii_case(expected_hex.trim()) {
        Ok(())
    } else {
        Err(format!(
            "Не совпала контрольная сумма SHA-256 (ожидалось {}, получено {})",
            expected_hex.trim(),
            actual
        ))
    }
}

pub fn download_latest_zapret() -> Result<PathBuf, String> {
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(60))
        .user_agent(format!("zapret-control/{APP_VERSION}"))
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

    let tag_raw = release["tag_name"].as_str().unwrap_or("latest");
    let safe_tag: String = tag_raw
        .trim_start_matches(['v', 'V'])
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' { c } else { '_' })
        .collect();
    let folder_tag = if safe_tag.is_empty() { "latest".to_string() } else { safe_tag };

    let assets = release["assets"]
        .as_array()
        .ok_or_else(|| "Не найдены файлы в релизе GitHub".to_string())?;
    let (zip_url, expected_sha) = assets
        .iter()
        .find_map(|a| {
            let name = a["name"].as_str()?;
            if name.ends_with(".zip") {
                let url = a["browser_download_url"].as_str()?.to_string();
                let sha = a["digest"]
                    .as_str()
                    .and_then(|d| d.strip_prefix("sha256:"))
                    .map(|s| s.to_string());
                Some((url, sha))
            } else {
                None
            }
        })
        .ok_or_else(|| "Не найден .zip архив в последнем релизе".to_string())?;

    if !is_allowed_github_url(&zip_url) {
        return Err("Недопустимый URL загрузки релиза".to_string());
    }

    let bytes = client
        .get(&zip_url)
        .send()
        .and_then(|r| r.error_for_status())
        .and_then(|r| r.bytes())
        .map_err(|e| format!("Ошибка скачивания архива: {e}"))?;

    if let Some(ref exp) = expected_sha {
        verify_sha256_hex(&bytes, exp)?;
    }

    // Stop winws.exe / WinDivert before overwriting zapret files
    let _ = stop_zapret();

    let target_root = get_app_base_dir().join("zapret");
    fs::create_dir_all(&target_root).map_err(|e| format!("Не удалось создать папку: {e}"))?;

    let reader = std::io::Cursor::new(bytes);
    let mut archive = zip::ZipArchive::new(reader).map_err(|e| format!("Ошибка чтения ZIP: {e}"))?;

    let mut has_root_bin = false;
    for i in 0..archive.len() {
        if let Ok(entry) = archive.by_index(i) {
            if let Some(p) = entry.enclosed_name() {
                if p == Path::new("bin/winws.exe")
                    || p == Path::new("bin\\winws.exe")
                    || p == Path::new("bin/winws2.exe")
                    || p == Path::new("bin\\winws2.exe")
                {
                    has_root_bin = true;
                    break;
                }
            }
        }
    }

    let extract_dir = if has_root_bin {
        target_root.join(format!("zapret-discord-youtube-{folder_tag}"))
    } else {
        target_root.clone()
    };
    fs::create_dir_all(&extract_dir).map_err(|e| format!("Не удалось создать папку распаковки: {e}"))?;

    archive
        .extract(&extract_dir)
        .map_err(|e| format!("Ошибка распаковки ZIP: {e}"))?;

    // Migrate user lists from older Zapret 1 directories and remove them if Zapret 2 is installed
    if has_winws2_binary(&extract_dir) {
        if let Ok(entries) = fs::read_dir(&target_root) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_dir() && p != extract_dir && !has_winws2_binary(&p) && has_winws_binary(&p) {
                    for list_name in [
                        "list-general-user.txt",
                        "list-exclude-user.txt",
                        "ipset-exclude-user.txt",
                    ] {
                        let old_list = p.join("lists").join(list_name);
                        let new_list = extract_dir.join("lists").join(list_name);
                        if old_list.is_file() && !new_list.is_file() {
                            let _ = fs::create_dir_all(extract_dir.join("lists"));
                            let _ = fs::copy(&old_list, &new_list);
                        }
                    }
                    let _ = fs::remove_dir_all(&p);
                }
            }
        }
        return Ok(extract_dir);
    }

    if has_winws_binary(&extract_dir) {
        return Ok(extract_dir);
    }

    find_zapret_dir(None)
        .ok_or_else(|| "Архив распакован, но bin\\winws.exe / bin\\winws2.exe не найден".to_string())
}

#[derive(Debug, Clone)]
pub struct AppUpdateInfo {
    pub tag: String,
    pub notes: String,
    pub html_url: String,
    pub download_url: String,
    pub expected_sha256: Option<String>,
    pub is_zip: bool,
}

pub fn parse_semver(raw: &str) -> Option<(u64, u64, u64, u64)> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    let core = trimmed.split(['-', '+']).next()?.trim();
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let build = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    Some((major, minor, patch, build))
}

pub fn cleanup_old_self_update() {
    if let Ok(exe) = std::env::current_exe() {
        let old = PathBuf::from(format!("{}.old", exe.display()));
        if old.is_file() {
            let _ = fs::remove_file(old);
        }
        let staged = PathBuf::from(format!("{}.new", exe.display()));
        if staged.is_file() {
            let _ = fs::remove_file(staged);
        }
    }
}

#[derive(Debug, Clone)]
pub enum UpdateCheckOutcome {
    UpToDate,
    AlreadyNotified,
    Found(AppUpdateInfo),
}

pub fn parse_tag_from_release_location(location: &str) -> Option<String> {
    let trimmed = location.trim().trim_end_matches('/');
    let (_, tag) = trimmed.rsplit_once("/tag/")?;
    let clean = tag.split(['?', '#']).next()?.trim();
    if clean.is_empty() {
        None
    } else {
        Some(clean.to_string())
    }
}

fn check_latest_tag_via_redirect() -> Result<Option<String>, String> {
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(6))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(format!("zapret-control/{APP_VERSION}"))
        .build()
        .map_err(|e| e.to_string())?;

    let resp = client
        .head(SELF_RELEASE_REDIRECT_URL)
        .send()
        .map_err(|e| format!("Ошибка проверки обновлений: {e}"))?;

    if resp.status().is_redirection() {
        if let Some(loc) = resp.headers().get(reqwest::header::LOCATION).and_then(|v| v.to_str().ok()) {
            return Ok(parse_tag_from_release_location(loc));
        }
    }
    Ok(None)
}

pub fn check_app_update_fast(known_tag: Option<&str>) -> Result<UpdateCheckOutcome, String> {
    let local_ver = parse_semver(DISPLAY_VERSION)
        .or_else(|| parse_semver(APP_VERSION))
        .unwrap_or((1, 0, 0, 0));

    if let Some(tag) = check_latest_tag_via_redirect()? {
        if let Some(remote_ver) = parse_semver(&tag) {
            if remote_ver <= local_ver {
                return Ok(UpdateCheckOutcome::UpToDate);
            }
            if known_tag == Some(tag.as_str()) {
                return Ok(UpdateCheckOutcome::AlreadyNotified);
            }
        }
    }

    match check_app_update()? {
        Some(info) => {
            if known_tag == Some(info.tag.as_str()) {
                Ok(UpdateCheckOutcome::AlreadyNotified)
            } else {
                Ok(UpdateCheckOutcome::Found(info))
            }
        }
        None => Ok(UpdateCheckOutcome::UpToDate),
    }
}

pub fn check_app_update() -> Result<Option<AppUpdateInfo>, String> {
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(12))
        .user_agent(format!("zapret-control/{APP_VERSION}"))
        .build()
        .map_err(|e| e.to_string())?;

    let release_text = client
        .get(SELF_RELEASE_API)
        .send()
        .and_then(|r| r.error_for_status())
        .and_then(|r| r.text())
        .map_err(|e| format!("Ошибка проверки обновлений: {e}"))?;

    let release: serde_json::Value = serde_json::from_str(&release_text)
        .map_err(|e| format!("Ошибка ответа GitHub API: {e}"))?;

    let tag = release["tag_name"]
        .as_str()
        .ok_or_else(|| "В релизе отсутствует tag_name".to_string())?
        .to_string();

    let remote_ver = parse_semver(&tag)
        .ok_or_else(|| format!("Некорректный формат версии: {tag}"))?;
    let local_ver = parse_semver(DISPLAY_VERSION)
        .or_else(|| parse_semver(APP_VERSION))
        .unwrap_or((1, 0, 0, 0));

    if remote_ver <= local_ver {
        return Ok(None);
    }

    let assets = release["assets"]
        .as_array()
        .ok_or_else(|| "В релизе нет файлов для загрузки".to_string())?;

    let exe_asset = assets.iter().find(|a| {
        a["name"]
            .as_str()
            .map(|n| n.eq_ignore_ascii_case("zapret-control.exe"))
            .unwrap_or(false)
    });
    let zip_asset = assets.iter().find(|a| {
        a["name"]
            .as_str()
            .map(|n| n.to_ascii_lowercase().ends_with(".zip"))
            .unwrap_or(false)
    });

    let (chosen, is_zip) = if let Some(a) = exe_asset {
        (a, false)
    } else if let Some(a) = zip_asset {
        (a, true)
    } else {
        return Err("В новом релизе не найден zapret-control.exe".to_string());
    };

    let download_url = chosen["browser_download_url"]
        .as_str()
        .ok_or_else(|| "Не найден URL загрузки обновления".to_string())?
        .to_string();

    if !is_allowed_github_url(&download_url) {
        return Err("Недопустимый URL обновления".to_string());
    }

    let expected_sha256 = chosen["digest"]
        .as_str()
        .and_then(|d| d.strip_prefix("sha256:"))
        .map(|s| s.to_string());

    let html_url = release["html_url"]
        .as_str()
        .unwrap_or("https://github.com/jdhka-dev/zapret-control/releases")
        .to_string();
    let notes = release["body"].as_str().unwrap_or("").trim().to_string();

    Ok(Some(AppUpdateInfo {
        tag,
        notes,
        html_url,
        download_url,
        expected_sha256,
        is_zip,
    }))
}

pub enum AppUpdateEvent {
    Progress {
        downloaded: u64,
        total: Option<u64>,
    },
    Finished(Result<PathBuf, String>),
}

pub fn download_and_apply_app_update_with_progress(
    info: &AppUpdateInfo,
    tx: &Sender<AppUpdateEvent>,
) -> Result<PathBuf, String> {
    if !is_allowed_github_url(&info.download_url) {
        return Err("Недопустимый URL загрузки обновления".to_string());
    }

    let client = reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(120))
        .user_agent(format!("zapret-control/{APP_VERSION}"))
        .build()
        .map_err(|e| e.to_string())?;

    let mut resp = client
        .get(&info.download_url)
        .send()
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("Ошибка скачивания обновления: {e}"))?;

    let total = resp.content_length();
    let _ = tx.send(AppUpdateEvent::Progress {
        downloaded: 0,
        total,
    });

    let mut bytes = Vec::with_capacity(total.unwrap_or(10 * 1024 * 1024) as usize);
    let mut buf = [0u8; 32 * 1024];
    let mut last_notify = Instant::now();
    loop {
        let n = std::io::Read::read(&mut resp, &mut buf)
            .map_err(|e| format!("Ошибка чтения потока загрузки: {e}"))?;
        if n == 0 {
            break;
        }
        bytes.extend_from_slice(&buf[..n]);
        if last_notify.elapsed() >= Duration::from_millis(60) {
            last_notify = Instant::now();
            let _ = tx.send(AppUpdateEvent::Progress {
                downloaded: bytes.len() as u64,
                total,
            });
        }
    }
    let _ = tx.send(AppUpdateEvent::Progress {
        downloaded: bytes.len() as u64,
        total: Some(bytes.len() as u64),
    });

    if let Some(ref exp) = info.expected_sha256 {
        verify_sha256_hex(&bytes, exp)?;
    }

    let exe_bytes: Vec<u8> = if info.is_zip {
        let reader = std::io::Cursor::new(&bytes[..]);
        let mut archive =
            zip::ZipArchive::new(reader).map_err(|e| format!("Ошибка чтения ZIP: {e}"))?;
        let mut found = None;
        for i in 0..archive.len() {
            let mut entry = archive
                .by_index(i)
                .map_err(|e| format!("Ошибка чтения записи ZIP: {e}"))?;
            let is_target = entry
                .enclosed_name()
                .and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()))
                .map(|n| n == "zapret-control.exe")
                .unwrap_or(false);
            if is_target {
                let mut zbuf = Vec::with_capacity(entry.size() as usize);
                std::io::Read::read_to_end(&mut entry, &mut zbuf)
                    .map_err(|e| format!("Ошибка извлечения exe: {e}"))?;
                found = Some(zbuf);
                break;
            }
        }
        found.ok_or_else(|| "В архиве обновления не найден zapret-control.exe".to_string())?
    } else {
        bytes
    };

    if exe_bytes.len() < 512 * 1024 || &exe_bytes[..2] != b"MZ" {
        return Err("Скачанный файл не является корректным Windows EXE".to_string());
    }

    // Stop active winws.exe / winws2.exe before replacing and restarting app
    let _ = stop_zapret();

    let current_exe =
        std::env::current_exe().map_err(|e| format!("Не удалось определить путь exe: {e}"))?;
    let exe_dir = current_exe
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(get_app_base_dir);
    let new_path = PathBuf::from(format!("{}.new", current_exe.display()));
    let old_path = PathBuf::from(format!("{}.old", current_exe.display()));

    if old_path.exists() {
        let _ = fs::remove_file(&old_path);
    }
    fs::write(&new_path, &exe_bytes)
        .map_err(|e| format!("Не удалось записать обновление: {e}"))?;

    if let Err(e) = fs::rename(&current_exe, &old_path) {
        let _ = fs::remove_file(&new_path);
        return Err(format!("Не удалось подготовить замену exe: {e}"));
    }

    if let Err(e) = fs::rename(&new_path, &current_exe) {
        let _ = fs::rename(&old_path, &current_exe);
        let _ = fs::remove_file(&new_path);
        return Err(format!("Не удалось заменить exe: {e}"));
    }

    Command::new(&current_exe)
        .current_dir(&exe_dir)
        .spawn()
        .map_err(|e| format!("Обновление записано, но не удалось перезапустить: {e}"))?;

    Ok(current_exe)
}

#[allow(dead_code)]
pub fn download_and_apply_app_update(info: &AppUpdateInfo) -> Result<PathBuf, String> {
    let (tx, _rx) = std::sync::mpsc::channel();
    download_and_apply_app_update_with_progress(info, &tx)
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
