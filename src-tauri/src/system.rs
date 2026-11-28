use crate::models::{BinaryInfo, BinaryStatus, SystemStatus};
use crate::process::{run_hidden_capture, JobManager};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use sysinfo::Disks;
use tauri::{AppHandle, Manager};

pub const MIN_FREE_BYTES: u64 = 80 * 1024 * 1024; // 80 MB

static CACHED_BINARIES: OnceLock<BinaryStatus> = OnceLock::new();

pub fn resolve_binaries(app: &AppHandle) -> BinaryStatus {
    CACHED_BINARIES
        .get_or_init(|| scan_binaries(app))
        .clone()
}

pub fn scan_binaries(app: &AppHandle) -> BinaryStatus {
    let yt_dlp = find_binary(app, "yt-dlp");
    let ffmpeg = find_binary(app, "ffmpeg");
    let ffprobe = find_binary(app, "ffprobe");
    let aria2c = find_binary(app, "aria2c");
    let (js_runtime, js_runtime_path) = detect_js_runtime();

    BinaryStatus {
        yt_dlp,
        ffmpeg,
        ffprobe,
        aria2c,
        js_runtime,
        js_runtime_path,
    }
}

fn find_binary(app: &AppHandle, base_name: &str) -> BinaryInfo {
    let exe_name = if cfg!(target_os = "windows") {
        format!("{base_name}.exe")
    } else {
        base_name.to_string()
    };

    let mut bundled_candidates: Vec<PathBuf> = Vec::new();

    if let Ok(current_exe) = std::env::current_exe() {
        if let Some(exe_dir) = current_exe.parent() {
            bundled_candidates.push(exe_dir.join("resources").join("bin").join(&exe_name));
            bundled_candidates.push(exe_dir.join("bin").join(&exe_name));
            bundled_candidates.push(exe_dir.join(&exe_name));
        }
    }

    if let Ok(res_dir) = app.path().resource_dir() {
        bundled_candidates.push(res_dir.join("resources").join("bin").join(&exe_name));
        bundled_candidates.push(res_dir.join("bin").join(&exe_name));
    }

    // Dev fallback relative to src-tauri
    if let Ok(cwd) = std::env::current_dir() {
        bundled_candidates.push(cwd.join("resources").join("bin").join(&exe_name));
        bundled_candidates.push(cwd.join("src-tauri").join("resources").join("bin").join(&exe_name));
    }

    for candidate in bundled_candidates {
        if candidate.is_file() {
            if let Some(err) = check_shared_ffmpeg_dlls(base_name, &candidate) {
                return BinaryInfo {
                    found: false,
                    path: Some(candidate.to_string_lossy().to_string()),
                    source: "missing_dlls".to_string(),
                    error: Some(err),
                };
            }
            return BinaryInfo {
                found: true,
                path: Some(candidate.to_string_lossy().to_string()),
                source: "bundled".to_string(),
                error: None,
            };
        }
    }

    if let Ok(path_found) = which::which(&exe_name).or_else(|_| which::which(base_name)) {
        if let Some(err) = check_shared_ffmpeg_dlls(base_name, &path_found) {
            return BinaryInfo {
                found: false,
                path: Some(path_found.to_string_lossy().to_string()),
                source: "missing_dlls".to_string(),
                error: Some(err),
            };
        }
        return BinaryInfo {
            found: true,
            path: Some(path_found.to_string_lossy().to_string()),
            source: "path".to_string(),
            error: None,
        };
    }

    #[cfg(target_os = "windows")]
    {
        if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
            let winget_link = PathBuf::from(local_app_data)
                .join("Microsoft")
                .join("WinGet")
                .join("Links")
                .join(&exe_name);
            if winget_link.is_file() {
                return BinaryInfo {
                    found: true,
                    path: Some(winget_link.to_string_lossy().to_string()),
                    source: "path".to_string(),
                    error: None,
                };
            }
        }
    }

    BinaryInfo {
        found: false,
        path: None,
        source: "missing".to_string(),
        error: None,
    }
}

fn check_shared_ffmpeg_dlls(base_name: &str, exe_path: &Path) -> Option<String> {
    if !cfg!(target_os = "windows") || (base_name != "ffmpeg" && base_name != "ffprobe") {
        return None;
    }
    let meta = std::fs::metadata(exe_path).ok()?;
    // Shared FFmpeg builds are ~200KB-1MB stubs that require avcodec-*.dll in the same directory
    if meta.len() < 2_000_000 {
        let parent = exe_path.parent()?;
        let has_avcodec = std::fs::read_dir(parent)
            .ok()
            .into_iter()
            .flatten()
            .flatten()
            .any(|e| {
                let name = e.file_name().to_string_lossy().to_lowercase();
                name.starts_with("avcodec") && name.ends_with(".dll")
            });
        if !has_avcodec {
            return Some(format!(
                "{} is a shared build missing companion DLLs (e.g. avcodec-62.dll). Replace with a static/essentials build or copy all FFmpeg .dll files into {}.",
                exe_path.file_name().unwrap_or_default().to_string_lossy(),
                parent.display()
            ));
        }
    }
    None
}

pub fn detect_js_runtime() -> (Option<String>, Option<String>) {
    let candidates = [
        ("deno", "deno"),
        ("node", "node"),
        ("quickjs", "qjs"),
        ("quickjs", "quickjs"),
    ];

    for (runtime_name, bin_name) in candidates {
        if let Ok(p) = which::which(bin_name) {
            return (
                Some(runtime_name.to_string()),
                Some(p.to_string_lossy().to_string()),
            );
        }
    }

    (None, None)
}

pub fn get_free_space_bytes(target_dir: &str) -> u64 {
    #[cfg(target_os = "windows")]
    {
        if let Some(bytes) = win32_free_disk_space(target_dir) {
            return bytes;
        }
    }

    let path = Path::new(target_dir);
    let existing = find_existing_ancestor(path);
    let disks = Disks::new_with_refreshed_list();
    let mut best_match_len = 0usize;
    let mut free = 0u64;

    for disk in &disks {
        let mount = disk.mount_point();
        if existing.starts_with(mount) {
            let len = mount.as_os_str().len();
            if len >= best_match_len {
                best_match_len = len;
                free = disk.available_space();
            }
        }
    }
    free
}

fn find_existing_ancestor(path: &Path) -> PathBuf {
    let mut cur = path.to_path_buf();
    while !cur.exists() {
        if !cur.pop() {
            break;
        }
    }
    if cur.as_os_str().is_empty() {
        std::env::current_dir().unwrap_or_else(|_| PathBuf::from("C:\\"))
    } else {
        cur
    }
}

#[cfg(target_os = "windows")]
fn win32_free_disk_space(target_dir: &str) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

    let existing = find_existing_ancestor(Path::new(target_dir));
    let mut wide: Vec<u16> = existing.as_os_str().encode_wide().collect();
    wide.push(0);

    let mut free_bytes_available = 0u64;
    let res = unsafe {
        GetDiskFreeSpaceExW(
            PCWSTR(wide.as_ptr()),
            Some(&mut free_bytes_available),
            None,
            None,
        )
    };
    if res.is_ok() {
        Some(free_bytes_available)
    } else {
        None
    }
}

#[cfg(target_os = "windows")]
pub fn is_metered_network() -> bool {
    use windows::Networking::Connectivity::{NetworkCostType, NetworkInformation};

    let Ok(profile) = NetworkInformation::GetInternetConnectionProfile() else {
        return false;
    };
    let Ok(cost) = profile.GetConnectionCost() else {
        return false;
    };
    let Ok(cost_type) = cost.NetworkCostType() else {
        return false;
    };
    matches!(cost_type, NetworkCostType::Fixed | NetworkCostType::Variable)
}

#[cfg(not(target_os = "windows"))]
pub fn is_metered_network() -> bool {
    false
}

pub async fn detect_hw_encoder(job_manager: &JobManager, ffmpeg_path: Option<&str>) -> String {
    let Some(ffmpeg) = ffmpeg_path else {
        return "libx264".to_string();
    };

    let Ok((code, stdout, _stderr)) =
        run_hidden_capture(job_manager, ffmpeg, ["-hide_banner", "-encoders"]).await
    else {
        return "libx264".to_string();
    };

    if code != 0 {
        return "libx264".to_string();
    }

    for candidate in ["h264_nvenc", "h264_amf", "h264_qsv"] {
        if stdout.contains(candidate) && test_hw_encoder(job_manager, ffmpeg, candidate).await {
            return candidate.to_string();
        }
    }

    "libx264".to_string()
}

async fn test_hw_encoder(job_manager: &JobManager, ffmpeg: &str, encoder: &str) -> bool {
    let args = [
        "-hide_banner",
        "-loglevel",
        "error",
        "-f",
        "lavfi",
        "-i",
        "color=c=black:s=64x64:d=0.1",
        "-c:v",
        encoder,
        "-f",
        "null",
        "-",
    ];
    match run_hidden_capture(job_manager, ffmpeg, args).await {
        Ok((code, _, _)) => code == 0,
        Err(_) => false,
    }
}

pub fn build_system_status(
    app: &AppHandle,
    download_dir: &str,
    cached_hw_encoder: &str,
) -> SystemStatus {
    SystemStatus {
        metered: is_metered_network(),
        free_bytes: get_free_space_bytes(download_dir),
        binaries: scan_binaries(app),
        hw_encoder: cached_hw_encoder.to_string(),
    }
}

pub fn open_file_native(path: &str) -> Result<(), String> {
    let p = Path::new(path);
    if !p.exists() {
        return Err(format!("File does not exist: {path}"));
    }

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        let win_path = normalize_win_path(p);
        std::process::Command::new("explorer.exe")
            .raw_arg(format!("\"{win_path}\""))
            .spawn()
            .map_err(|e| format!("Failed to open file: {e}"))?;
        Ok(())
    }

    #[cfg(not(target_os = "windows"))]
    {
        std::process::Command::new("xdg-open")
            .arg(path)
            .spawn()
            .map_err(|e| format!("Failed to open file: {e}"))?;
        Ok(())
    }
}

#[cfg(target_os = "windows")]
fn normalize_win_path(p: &Path) -> String {
    let raw = std::fs::canonicalize(p)
        .unwrap_or_else(|_| p.to_path_buf())
        .to_string_lossy()
        .to_string();
    let stripped = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    stripped.replace('/', "\\")
}

pub fn open_in_explorer_native(path: &str) -> Result<(), String> {
    let p = Path::new(path);

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;

        if p.is_dir() {
            let dir_str = normalize_win_path(p);
            std::process::Command::new("explorer.exe")
                .raw_arg(format!("\"{dir_str}\""))
                .spawn()
                .map_err(|e| format!("Failed to open folder: {e}"))?;
            return Ok(());
        }

        if p.is_file() {
            let file_str = normalize_win_path(p);
            std::process::Command::new("explorer.exe")
                .raw_arg(format!("/select,\"{file_str}\""))
                .spawn()
                .map_err(|e| format!("Failed to open Explorer: {e}"))?;
            return Ok(());
        }

        if let Some(parent) = p.parent() {
            if parent.exists() {
                let dir_str = normalize_win_path(parent);
                std::process::Command::new("explorer.exe")
                    .raw_arg(format!("\"{dir_str}\""))
                    .spawn()
                    .map_err(|e| format!("Failed to open folder: {e}"))?;
                return Ok(());
            }
        }
        return Err(format!("Path does not exist: {path}"));
    }

    #[cfg(not(target_os = "windows"))]
    {
        let target = if p.is_dir() {
            p
        } else {
            p.parent().unwrap_or(p)
        };
        if !target.exists() {
            return Err(format!("Path does not exist: {path}"));
        }
        std::process::Command::new("xdg-open")
            .arg(target)
            .spawn()
            .map_err(|e| format!("Failed to open folder: {e}"))?;
        Ok(())
    }
}

#[cfg(target_os = "windows")]
pub fn notify_download_complete(title: &str, format_badge: &str) {
    use windows::core::HSTRING;
    use windows::Data::Xml::Dom::XmlDocument;
    use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};

    let safe_title = escape_xml(title);
    let safe_badge = escape_xml(format_badge);
    let xml_str = format!(
        "<toast><visual><binding template=\"ToastGeneric\"><text>Download Complete</text><text>{safe_title}</text><text>{safe_badge}</text></binding></visual></toast>"
    );

    let Ok(doc) = XmlDocument::new() else {
        return;
    };
    if doc.LoadXml(&HSTRING::from(xml_str)).is_err() {
        return;
    }
    let Ok(toast) = ToastNotification::CreateToastNotification(&doc) else {
        return;
    };
    // Try registered Tauri bundle AUMID first, then fallback to product name
    let notifier = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from("com.vloader.desktop"))
        .or_else(|_| ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from("Vloader")));
    if let Ok(n) = notifier {
        let _ = n.Show(&toast);
    }
}

#[cfg(not(target_os = "windows"))]
pub fn notify_download_complete(_title: &str, _format_badge: &str) {}

fn escape_xml(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}
