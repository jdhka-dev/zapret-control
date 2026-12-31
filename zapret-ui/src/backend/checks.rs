use super::*;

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
