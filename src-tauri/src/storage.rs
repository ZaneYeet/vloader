use crate::models::{AppSettings, HistoryItem};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::sync::RwLock;

pub struct Storage {
    settings_path: PathBuf,
    history_path: PathBuf,
    settings: RwLock<AppSettings>,
    history: RwLock<Vec<HistoryItem>>,
}

impl Storage {
    pub fn new(app_data_dir: PathBuf) -> Result<Self, String> {
        std::fs::create_dir_all(&app_data_dir)
            .map_err(|e| format!("Failed to create app data dir: {e}"))?;

        let settings_path = app_data_dir.join("settings.json");
        let history_path = app_data_dir.join("history.json");

        let mut settings = load_json_or_default::<AppSettings>(&settings_path);
        settings.concurrent_fragments = settings.concurrent_fragments.clamp(1, 8);
        let history = load_json_or_default::<Vec<HistoryItem>>(&history_path);

        Ok(Self {
            settings_path,
            history_path,
            settings: RwLock::new(settings),
            history: RwLock::new(history),
        })
    }

    pub async fn get_settings(&self) -> AppSettings {
        self.settings.read().await.clone()
    }

    pub async fn save_settings(&self, mut next: AppSettings) -> Result<AppSettings, String> {
        match next.nav_position.as_str() {
            "left" | "right" | "top" | "bottom" => {}
            _ => next.nav_position = "left".to_string(),
        }
        next.max_concurrent_downloads = next.max_concurrent_downloads.clamp(1, 5);
        next.concurrent_fragments = next.concurrent_fragments.clamp(1, 8);

        let data = serde_json::to_vec_pretty(&next)
            .map_err(|e| format!("Failed to serialize settings: {e}"))?;
        atomic_write_with_retry(&self.settings_path, &data).await?;
        *self.settings.write().await = next.clone();
        Ok(next)
    }

    pub async fn get_history(&self) -> Vec<HistoryItem> {
        self.history.read().await.clone()
    }

    pub async fn find_history_by_url(&self, url: &str) -> Option<HistoryItem> {
        let target_key = canonical_media_key(url);
        let guard = self.history.read().await;
        guard
            .iter()
            .find(|item| canonical_media_key(&item.url) == target_key)
            .cloned()
    }

    pub async fn add_history_item(&self, item: HistoryItem) -> Result<(), String> {
        let mut guard = self.history.write().await;
        guard.insert(0, item);
        let data = serde_json::to_vec_pretty(&*guard)
            .map_err(|e| format!("Failed to serialize history: {e}"))?;
        atomic_write_with_retry(&self.history_path, &data).await
    }

    pub async fn delete_history_item(
        &self,
        id: &str,
        delete_file: bool,
    ) -> Result<Vec<HistoryItem>, String> {
        let mut guard = self.history.write().await;
        let mut path_to_delete: Option<String> = None;
        guard.retain(|item| {
            if item.id == id {
                path_to_delete = Some(item.file_path.clone());
                false
            } else {
                true
            }
        });

        if delete_file {
            if let Some(p) = path_to_delete {
                let pb = PathBuf::from(&p);
                if pb.exists() {
                    let _ = tokio::fs::remove_file(&pb).await;
                }
            }
        }

        let data = serde_json::to_vec_pretty(&*guard)
            .map_err(|e| format!("Failed to serialize history: {e}"))?;
        atomic_write_with_retry(&self.history_path, &data).await?;
        Ok(guard.clone())
    }
}

fn canonical_media_key(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    if let Some(idx) = trimmed.find("v=") {
        let rest = &trimmed[idx + 2..];
        let id: String = rest
            .chars()
            .take_while(|&c| c != '&' && c != '#' && c != '?')
            .collect();
        if !id.is_empty() {
            return format!("yt:{id}");
        }
    }
    if let Some(idx) = trimmed.find("youtu.be/") {
        let rest = &trimmed[idx + 9..];
        let id: String = rest
            .chars()
            .take_while(|&c| c != '?' && c != '#' && c != '/')
            .collect();
        if !id.is_empty() {
            return format!("yt:{id}");
        }
    }
    if let Some(idx) = trimmed.find("/shorts/") {
        let rest = &trimmed[idx + 8..];
        let id: String = rest
            .chars()
            .take_while(|&c| c != '?' && c != '#' && c != '/')
            .collect();
        if !id.is_empty() {
            return format!("yt:{id}");
        }
    }
    trimmed.to_lowercase()
}

fn load_json_or_default<T: serde::de::DeserializeOwned + Default>(path: &Path) -> T {
    if !path.exists() {
        return T::default();
    }
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_default(),
        Err(_) => T::default(),
    }
}

pub async fn atomic_write_with_retry(target: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = target.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|e| format!("Failed to create parent directory: {e}"))?;
    }

    let tmp_name = format!(
        "{}.tmp",
        target
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("data")
    );
    let tmp_path = target.with_file_name(tmp_name);

    tokio::fs::write(&tmp_path, bytes)
        .await
        .map_err(|e| format!("Failed to write temp file: {e}"))?;

    let mut delay_ms = 25u64;
    for attempt in 0..5 {
        match tokio::fs::rename(&tmp_path, target).await {
            Ok(_) => return Ok(()),
            Err(e) => {
                if attempt == 4 {
                    let _ = tokio::fs::remove_file(&tmp_path).await;
                    return Err(format!(
                        "Failed to replace {} after 5 retries: {e}",
                        target.display()
                    ));
                }
                // On Windows, target may briefly be locked (WinError 32); remove & retry cleanly
                let _ = tokio::fs::remove_file(target).await;
                tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                delay_ms *= 2;
            }
        }
    }

    Ok(())
}
