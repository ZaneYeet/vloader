use crate::inspect;
use crate::models::ClipboardReadyEvent;
use crate::process::JobManager;
use crate::storage::Storage;
use crate::system;
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Emitter};
use tokio::sync::RwLock;

pub fn spawn_clipboard_watcher(
    app: AppHandle,
    storage: Arc<Storage>,
    job_manager: Arc<JobManager>,
    ready_slot: Arc<RwLock<Option<ClipboardReadyEvent>>>,
) {
    tauri::async_runtime::spawn(async move {
        let mut last_seq = get_clipboard_seq();
        let mut last_url = String::new();

        loop {
            tokio::time::sleep(Duration::from_millis(900)).await;

            let seq = get_clipboard_seq();
            if seq == last_seq {
                continue;
            }
            last_seq = seq;

            let settings = storage.get_settings().await;
            if !settings.clipboard_watcher {
                continue;
            }

            let Some(text) = read_clipboard_text() else {
                continue;
            };

            let trimmed = text.trim();
            if trimmed.is_empty() || trimmed == last_url || !is_supported_media_url(trimmed) {
                continue;
            }
            last_url = trimmed.to_string();

            let binaries = system::resolve_binaries(&app);
            if !binaries.yt_dlp.found {
                continue;
            }

            if let Ok(resp) =
                inspect::inspect_media(&job_manager, &binaries, &settings, trimmed).await
            {
                let payload = ClipboardReadyEvent {
                    url: trimmed.to_string(),
                    data: resp,
                };
                *ready_slot.write().await = Some(payload.clone());
                let _ = app.emit("clipboard:media-ready", payload);
            }
        }
    });
}

fn is_supported_media_url(url: &str) -> bool {
    if url.contains('\n') || url.contains('\r') || url.contains(' ') {
        return false;
    }
    let lower = url.to_lowercase();
    if !lower.starts_with("http://") && !lower.starts_with("https://") {
        return false;
    }
    const HOSTS: [&str; 14] = [
        "youtube.com/",
        "youtu.be/",
        "music.youtube.com/",
        "vimeo.com/",
        "tiktok.com/",
        "instagram.com/",
        "twitter.com/",
        "x.com/",
        "twitch.tv/",
        "soundcloud.com/",
        "reddit.com/",
        "dailymotion.com/",
        "facebook.com/",
        "fb.watch/",
    ];
    HOSTS.iter().any(|h| lower.contains(h))
}

#[cfg(target_os = "windows")]
fn get_clipboard_seq() -> u32 {
    use windows::Win32::System::DataExchange::GetClipboardSequenceNumber;
    unsafe { GetClipboardSequenceNumber() }
}

#[cfg(not(target_os = "windows"))]
fn get_clipboard_seq() -> u32 {
    0
}

#[cfg(target_os = "windows")]
fn read_clipboard_text() -> Option<String> {
    use windows::Win32::Foundation::HGLOBAL;
    use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
    use windows::Win32::System::Memory::{GlobalLock, GlobalUnlock};

    const CF_UNICODETEXT: u32 = 13;

    struct ClipboardGuard;
    impl Drop for ClipboardGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseClipboard();
            }
        }
    }

    unsafe {
        if OpenClipboard(None).is_err() {
            return None;
        }
        let _guard = ClipboardGuard;
        let handle = GetClipboardData(CF_UNICODETEXT).ok()?;
        let hglobal = HGLOBAL(handle.0);
        let ptr = GlobalLock(hglobal) as *const u16;
        if ptr.is_null() {
            return None;
        }

        let mut len = 0usize;
        while len < 4096 && *ptr.add(len) != 0 {
            len += 1;
        }
        let slice = std::slice::from_raw_parts(ptr, len);
        let text = String::from_utf16_lossy(slice);
        let _ = GlobalUnlock(hglobal);
        Some(text)
    }
}

#[cfg(not(target_os = "windows"))]
fn read_clipboard_text() -> Option<String> {
    None
}
