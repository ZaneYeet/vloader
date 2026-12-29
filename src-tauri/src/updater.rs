use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use tauri::{AppHandle, Emitter};
use tokio::io::AsyncWriteExt;

const GITHUB_LATEST_RELEASE_API: &str =
    "https://api.github.com/repos/ZaneYeet/vloader/releases/latest";
const GITHUB_USER_AGENT: &str = "Vloader-Updater/1.1.0";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub latest_version: String,
    pub update_available: bool,
    pub release_url: String,
    pub download_url: Option<String>,
    pub asset_name: Option<String>,
    pub notes: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateProgressEvent {
    pub stage: String, // "downloading" | "installing"
    pub progress_pct: f64,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    html_url: String,
    body: Option<String>,
    assets: Vec<GhAsset>,
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
}

pub fn parse_semver(raw: &str) -> Option<(u64, u64, u64)> {
    let clean = raw.trim().trim_start_matches(['v', 'V']);
    let core = clean.split(['-', '+']).next().unwrap_or(clean);
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    Some((major, minor, patch))
}

pub fn is_newer_version(current: &str, latest: &str) -> bool {
    match (parse_semver(current), parse_semver(latest)) {
        (Some(c), Some(l)) => l > c,
        _ => false,
    }
}

fn is_allowed_github_download_url(url: &str) -> bool {
    url.starts_with("https://github.com/ZaneYeet/vloader/")
        || url.starts_with("https://objects.githubusercontent.com/")
        || url.starts_with("https://release-assets.githubusercontent.com/")
}

pub async fn check_for_update() -> Result<UpdateCheckResult, String> {
    let current_version = env!("CARGO_PKG_VERSION").to_string();
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(12))
        .user_agent(GITHUB_USER_AGENT)
        .build()
        .map_err(|e| format!("Failed to initialize HTTP client: {e}"))?;

    let resp = client
        .get(GITHUB_LATEST_RELEASE_API)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| format!("Could not reach GitHub Releases: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!("GitHub API returned HTTP {}", resp.status()));
    }

    let release: GhRelease = resp
        .json()
        .await
        .map_err(|e| format!("Failed to parse GitHub release metadata: {e}"))?;

    let latest_version = release.tag_name.trim_start_matches(['v', 'V']).to_string();
    let update_available = is_newer_version(&current_version, &latest_version);

    let asset = release
        .assets
        .iter()
        .find(|a| a.name.to_lowercase().ends_with("-setup.exe"))
        .or_else(|| {
            release
                .assets
                .iter()
                .find(|a| a.name.to_lowercase().ends_with(".exe"))
        });

    Ok(UpdateCheckResult {
        current_version,
        latest_version,
        update_available,
        release_url: release.html_url,
        download_url: asset.map(|a| a.browser_download_url.clone()),
        asset_name: asset.map(|a| a.name.clone()),
        notes: release.body.unwrap_or_default(),
    })
}

pub async fn download_and_launch_update(
    app: &AppHandle,
    download_url: &str,
) -> Result<(), String> {
    if !is_allowed_github_download_url(download_url) {
        return Err("Refusing update from untrusted download URL.".to_string());
    }

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(300))
        .user_agent(GITHUB_USER_AGENT)
        .build()
        .map_err(|e| format!("Failed to initialize HTTP client: {e}"))?;

    let mut resp = client
        .get(download_url)
        .send()
        .await
        .map_err(|e| format!("Failed to download update: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!("Update download failed with HTTP {}", resp.status()));
    }

    let final_url = resp.url().as_str();
    if !is_allowed_github_download_url(final_url) {
        return Err("Redirected to an untrusted update host.".to_string());
    }

    let total_bytes = resp.content_length().unwrap_or(0);
    let temp_dir = std::env::temp_dir();
    let installer_path = temp_dir.join("Vloader-update-setup.exe");

    let mut file = tokio::fs::File::create(&installer_path)
        .await
        .map_err(|e| format!("Failed to create temporary installer file: {e}"))?;

    let mut downloaded: u64 = 0;
    let mut last_pct_emit: f64 = -1.0;

    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| format!("Failed reading update stream: {e}"))?
    {
        file.write_all(&chunk)
            .await
            .map_err(|e| format!("Failed writing update installer: {e}"))?;
        downloaded += chunk.len() as u64;

        let pct = if total_bytes > 0 {
            ((downloaded as f64 / total_bytes as f64) * 100.0).clamp(0.0, 100.0)
        } else {
            0.0
        };
        if (pct - last_pct_emit).abs() >= 1.0 || downloaded == total_bytes {
            last_pct_emit = pct;
            let _ = app.emit(
                "update:progress",
                UpdateProgressEvent {
                    stage: "downloading".to_string(),
                    progress_pct: pct,
                    downloaded_bytes: downloaded,
                    total_bytes,
                },
            );
        }
    }

    file.flush()
        .await
        .map_err(|e| format!("Failed flushing update installer: {e}"))?;
    drop(file);

    let _ = app.emit(
        "update:progress",
        UpdateProgressEvent {
            stage: "installing".to_string(),
            progress_pct: 100.0,
            downloaded_bytes: downloaded,
            total_bytes: total_bytes.max(downloaded),
        },
    );

    spawn_silent_update_and_relaunch(&installer_path)?;
    Ok(())
}

#[cfg(target_os = "windows")]
fn spawn_silent_update_and_relaunch(installer_path: &PathBuf) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x08000000;
    const DETACHED_PROCESS: u32 = 0x00000008;

    let current_exe = std::env::current_exe()
        .map_err(|e| format!("Cannot resolve current Vloader executable path: {e}"))?;
    let install_dir = current_exe
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| {
            dirs::data_local_dir()
                .unwrap_or_else(std::env::temp_dir)
                .join("Vloader")
        });

    let script_path = std::env::temp_dir().join("vloader-self-update.cmd");
    let pid = std::process::id();
    let installer_str = installer_path.to_string_lossy();
    let install_dir_str = install_dir.to_string_lossy();
    let relaunch_exe_str = current_exe.to_string_lossy();

    // Wait for running Vloader.exe to exit, run NSIS silent update, then relaunch Vloader.exe
    let script = format!(
        "@echo off\r\n\
         :wait_exit\r\n\
         tasklist /FI \"PID eq {pid}\" 2>NUL | find /I \"{pid}\" >NUL\r\n\
         if not errorlevel 1 (\r\n\
           timeout /t 1 /nobreak >NUL\r\n\
           goto wait_exit\r\n\
         )\r\n\
         start /wait \"\" \"{installer_str}\" /S /D={install_dir_str}\r\n\
         if exist \"{relaunch_exe_str}\" (\r\n\
           start \"\" \"{relaunch_exe_str}\"\r\n\
         )\r\n\
         del /f /q \"{installer_str}\" >NUL 2>&1\r\n\
         del /f /q \"%~f0\" >NUL 2>&1\r\n"
    );

    std::fs::write(&script_path, script)
        .map_err(|e| format!("Failed to write update helper script: {e}"))?;

    std::process::Command::new("cmd.exe")
        .args(["/C", &script_path.to_string_lossy()])
        .creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS)
        .spawn()
        .map_err(|e| format!("Failed to launch update helper: {e}"))?;

    Ok(())
}

#[cfg(not(target_os = "windows"))]
fn spawn_silent_update_and_relaunch(_installer_path: &PathBuf) -> Result<(), String> {
    Err("Self-update relaunch is only supported on Windows.".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_semver_comparison() {
        assert!(is_newer_version("1.0.0", "1.1.0"));
        assert!(is_newer_version("1.0.0", "v1.0.1"));
        assert!(!is_newer_version("1.1.0", "1.1.0"));
        assert!(!is_newer_version("1.2.0", "1.1.9"));
    }

    #[test]
    fn test_github_url_allowlist() {
        assert!(is_allowed_github_download_url(
            "https://github.com/ZaneYeet/vloader/releases/download/v1.1.0/Vloader_1.1.0_x64-setup.exe"
        ));
        assert!(is_allowed_github_download_url(
            "https://objects.githubusercontent.com/github-production-release-asset/123"
        ));
        assert!(!is_allowed_github_download_url("https://evil.example.com/setup.exe"));
    }
}
