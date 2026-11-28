use crate::models::AppSettings;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

static PREFER_IPV4: AtomicBool = AtomicBool::new(false);

pub fn prefer_ipv4() -> bool {
    PREFER_IPV4.load(Ordering::Relaxed)
}

pub fn set_prefer_ipv4(val: bool) {
    PREFER_IPV4.store(val, Ordering::Relaxed);
}

pub fn is_bot_challenge_error(text: &str) -> bool {
    let lower = text.to_lowercase();
    lower.contains("confirm you're not a bot")
        || lower.contains("confirm you\u{2019}re not a bot")
        || lower.contains("sign in to confirm")
        || lower.contains("use --cookies-from-browser")
        || lower.contains("use --cookies for the authentication")
        || lower.contains("bot detection")
}

pub fn is_cookie_db_error(text: &str) -> bool {
    let lower = text.to_lowercase();
    lower.contains("could not find") && lower.contains("cookies database")
        || lower.contains("could not copy chrome cookie")
        || lower.contains("could not copy edge cookie")
        || lower.contains("could not copy brave cookie")
        || lower.contains("failed to decrypt")
        || lower.contains("dpapi")
        || lower.contains("cookie database")
}

pub fn resolve_auth_args(settings: &AppSettings) -> Vec<String> {
    let cookies_path = settings.cookies_file.trim();
    if !cookies_path.is_empty() && PathBuf::from(cookies_path).is_file() {
        return vec!["--cookies".to_string(), cookies_path.to_string()];
    }
    resolve_cookie_args(&settings.cookie_browser)
}

pub fn resolve_cookie_args(cookie_browser: &str) -> Vec<String> {
    let normalized = cookie_browser.trim().to_lowercase();
    if normalized.is_empty() || normalized == "none" {
        return Vec::new();
    }

    if normalized == "zen" {
        if let Some(zen_profile) = find_zen_profile_path() {
            return vec![
                "--cookies-from-browser".to_string(),
                format!("firefox:{}", zen_profile.display()),
            ];
        }
        // Never fall back to "firefox" if Zen profile wasn't found — avoids "could not find firefox cookies database"
        return Vec::new();
    }

    if normalized == "firefox" && !has_firefox_cookies_db() {
        return Vec::new();
    }

    vec!["--cookies-from-browser".to_string(), normalized]
}

pub fn find_zen_profile_path() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    let zen_root = PathBuf::from(appdata).join("zen");
    if !zen_root.is_dir() {
        return None;
    }

    // 1. Check profiles.ini for the active [Install*] Default= or [Profile*] Default=1
    let ini_path = zen_root.join("profiles.ini");
    if let Ok(ini) = std::fs::read_to_string(&ini_path) {
        if let Some(p) = parse_gecko_default_from_ini(&zen_root, &ini) {
            if p.join("cookies.sqlite").is_file() {
                return Some(p);
            }
        }
    }

    // 2. Scan Profiles/ and pick the profile with the largest cookies.sqlite (active signed-in profile)
    let profiles_dir = zen_root.join("Profiles");
    if !profiles_dir.is_dir() {
        return None;
    }

    let mut best: Option<(u64, bool, PathBuf)> = None;
    if let Ok(entries) = std::fs::read_dir(&profiles_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if !p.is_dir() {
                continue;
            }
            let db = p.join("cookies.sqlite");
            if let Ok(meta) = std::fs::metadata(&db) {
                let name = p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_lowercase();
                let is_release = name.contains("default (release)") || name.contains("default-release");
                let size = meta.len();
                let replace = match &best {
                    None => true,
                    Some((b_size, b_rel, _)) => (size > *b_size) || (size == *b_size && is_release && !*b_rel),
                };
                if replace {
                    best = Some((size, is_release, p));
                }
            }
        }
    }

    best.map(|(_, _, p)| p)
}

fn parse_gecko_default_from_ini(base_dir: &Path, ini: &str) -> Option<PathBuf> {
    let mut in_install = false;
    for raw_line in ini.lines() {
        let line = raw_line.trim();
        if line.starts_with('[') {
            in_install = line.to_ascii_lowercase().starts_with("[install");
            continue;
        }
        if in_install {
            if let Some(rel) = line.strip_prefix("Default=") {
                let candidate = base_dir.join(rel.trim().replace('/', "\\"));
                if candidate.is_dir() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

fn has_firefox_cookies_db() -> bool {
    let Some(appdata) = std::env::var_os("APPDATA") else {
        return false;
    };
    let ff_profiles = PathBuf::from(appdata)
        .join("Mozilla")
        .join("Firefox")
        .join("Profiles");
    has_any_file_named(&ff_profiles, "cookies.sqlite")
}

fn has_chromium_cookies_db(user_data_dir: &Path) -> bool {
    if !user_data_dir.is_dir() {
        return false;
    }
    let Ok(entries) = std::fs::read_dir(user_data_dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_dir() {
            continue;
        }
        if p.join("Network").join("Cookies").is_file() || p.join("Cookies").is_file() {
            return true;
        }
    }
    false
}

fn has_any_file_named(dir: &Path, target: &str) -> bool {
    if !dir.is_dir() {
        return false;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() && p.join(target).is_file() {
            return true;
        }
    }
    false
}

/// Stage 1 (Most Automated): IPv4 route + alternative YouTube player clients (zero cookies needed).
pub fn client_fallback_variants() -> Vec<(&'static str, Vec<String>)> {
    vec![
        ("IPv4 network route", vec!["--force-ipv4".to_string()]),
        (
            "IPv4 + Android VR client",
            vec![
                "--force-ipv4".to_string(),
                "--extractor-args".to_string(),
                "youtube:player_client=android_vr".to_string(),
            ],
        ),
        (
            "Android VR client",
            vec![
                "--extractor-args".to_string(),
                "youtube:player_client=android_vr".to_string(),
            ],
        ),
        (
            "IPv4 + iOS / Mobile Web client",
            vec![
                "--force-ipv4".to_string(),
                "--extractor-args".to_string(),
                "youtube:player_client=ios,mweb".to_string(),
            ],
        ),
        (
            "IPv4 + TV / Safari Web client",
            vec![
                "--force-ipv4".to_string(),
                "--extractor-args".to_string(),
                "youtube:player_client=tv,web_safari".to_string(),
            ],
        ),
    ]
}

/// Stage 2 (Automated): Installed local browsers whose cookie databases actually exist on disk.
pub fn detect_available_browser_cookies(exclude_browser: &str) -> Vec<(String, Vec<String>)> {
    let excluded = exclude_browser.trim().to_lowercase();
    let mut out: Vec<(String, Vec<String>)> = Vec::new();

    if excluded != "zen" {
        if let Some(zen_profile) = find_zen_profile_path() {
            out.push((
                "Zen Browser".to_string(),
                vec![
                    "--cookies-from-browser".to_string(),
                    format!("firefox:{}", zen_profile.display()),
                ],
            ));
        }
    }

    if excluded != "firefox" && has_firefox_cookies_db() {
        out.push((
            "Firefox".to_string(),
            vec!["--cookies-from-browser".to_string(), "firefox".to_string()],
        ));
    }

    #[cfg(target_os = "windows")]
    {
        if let Some(local_appdata) = std::env::var_os("LOCALAPPDATA") {
            let base = PathBuf::from(local_appdata);
            let candidates = [
                ("chrome", "Chrome", base.join("Google").join("Chrome").join("User Data")),
                ("edge", "Edge", base.join("Microsoft").join("Edge").join("User Data")),
                ("brave", "Brave", base.join("BraveSoftware").join("Brave-Browser").join("User Data")),
            ];
            for (key, label, path) in candidates {
                if excluded != key && has_chromium_cookies_db(&path) {
                    out.push((
                        label.to_string(),
                        vec!["--cookies-from-browser".to_string(), key.to_string()],
                    ));
                }
            }
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        for (key, label) in [("chrome", "Chrome"), ("brave", "Brave")] {
            if excluded != key {
                out.push((
                    label.to_string(),
                    vec!["--cookies-from-browser".to_string(), key.to_string()],
                ));
            }
        }
    }

    out
}

pub fn format_bot_gate_error(tried_stages: &[String], saw_cookie_lock: bool) -> String {
    let stages_summary = if tried_stages.is_empty() {
        "Default client".to_string()
    } else {
        tried_stages.join(", ")
    };

    if saw_cookie_lock {
        format!(
            "BOT_GATE: YouTube asked to confirm you're not a bot. Tried: {stages_summary}. Browser cookie DB was locked or encrypted (close Chrome/Edge and retry, sign in to YouTube in Zen Browser, or import cookies.txt)."
        )
    } else {
        format!(
            "BOT_GATE: YouTube asked to confirm you're not a bot. Automated stages tried: {stages_summary}. Sign in to YouTube in Zen Browser or import cookies.txt to continue."
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_bot_challenge_detection() {
        assert!(is_bot_challenge_error(
            "ERROR: [youtube] xyz: Sign in to confirm you're not a bot. Use --cookies-from-browser"
        ));
        assert!(is_bot_challenge_error(
            "Sign in to confirm you\u{2019}re not a bot"
        ));
        assert!(!is_bot_challenge_error("ERROR: Video unavailable"));
    }

    #[test]
    fn test_cookie_lock_detection() {
        assert!(is_cookie_db_error(
            "ERROR: Could not copy Chrome cookie database."
        ));
        assert!(is_cookie_db_error(
            "ERROR: could not find firefox cookies database"
        ));
        assert!(!is_cookie_db_error("HTTP Error 404"));
    }
}
