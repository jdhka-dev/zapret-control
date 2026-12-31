use super::*;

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
