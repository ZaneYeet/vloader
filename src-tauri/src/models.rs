use serde::{Deserialize, Serialize};

fn default_true() -> bool {
    true
}

fn default_concurrent_fragments() -> u8 {
    6
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub nav_position: String,
    pub download_dir: String,
    pub default_video_container: String,
    pub default_audio_format: String,
    pub default_subtitle_lang: String,
    pub cookie_browser: String,
    pub metered_behavior: String,
    pub max_concurrent_downloads: usize,
    pub custom_ytdlp_args: String,
    #[serde(default = "default_true")]
    pub clipboard_watcher: bool,
    #[serde(default)]
    pub cookies_file: String,
    #[serde(default = "default_concurrent_fragments")]
    pub concurrent_fragments: u8,
    #[serde(default = "default_true")]
    pub force_ipv4: bool,
    #[serde(default)]
    pub use_aria2c: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        let default_dir = dirs::download_dir()
            .or_else(dirs::home_dir)
            .map(|p| p.join("Vloader").to_string_lossy().to_string())
            .unwrap_or_else(|| "C:\\Downloads\\Vloader".to_string());

        Self {
            nav_position: "left".to_string(),
            download_dir: default_dir,
            default_video_container: "mp4".to_string(),
            default_audio_format: "mp3".to_string(),
            default_subtitle_lang: "none".to_string(),
            cookie_browser: "none".to_string(),
            metered_behavior: "ask".to_string(),
            max_concurrent_downloads: 3,
            custom_ytdlp_args: String::new(),
            clipboard_watcher: true,
            cookies_file: String::new(),
            concurrent_fragments: 6,
            force_ipv4: true,
            use_aria2c: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchResult {
    pub id: String,
    pub title: String,
    pub url: String,
    pub thumbnail: String,
    pub duration_str: String,
    pub duration_sec: Option<u64>,
    pub channel: String,
    pub view_count: String,
    pub is_live: bool,
    pub is_short: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchPage {
    pub results: Vec<SearchResult>,
    pub continuation: Option<String>,
    pub has_more: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaFormat {
    pub format_id: String,
    pub ext: String,
    pub resolution: String,
    pub width: u32,
    pub height: u32,
    pub fps: Option<f64>,
    pub vcodec: String,
    pub acodec: String,
    pub has_video: bool,
    pub has_audio: bool,
    pub filesize: Option<u64>,
    pub is_estimated: bool,
    pub tbr: Option<f64>,
    pub format_note: String,
    pub compat_score: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioTrack {
    pub format_id: String,
    pub lang: String,
    pub label: String,
    pub ext: String,
    pub acodec: String,
    pub abr: Option<f64>,
    pub filesize: Option<u64>,
    pub is_original: bool,
    pub lang_pref: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubtitleTrack {
    pub lang: String,
    pub name: String,
    pub is_auto: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SingleVideoInfo {
    pub id: String,
    pub url: String,
    pub title: String,
    pub thumbnail: String,
    pub channel: String,
    pub duration_sec: Option<u64>,
    pub duration_str: String,
    pub is_live: bool,
    pub live_status: String,
    pub formats: Vec<MediaFormat>,
    pub audio_tracks: Vec<AudioTrack>,
    pub subtitles: Vec<SubtitleTrack>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlaylistEntry {
    pub index: usize,
    pub id: String,
    pub url: String,
    pub title: String,
    pub thumbnail: String,
    pub channel: String,
    pub duration_sec: Option<u64>,
    pub duration_str: String,
    pub is_live: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlaylistInfo {
    pub id: String,
    pub url: String,
    pub title: String,
    pub thumbnail: String,
    pub channel: String,
    pub entry_count: usize,
    pub entries: Vec<PlaylistEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum InspectResponse {
    SingleVideo(SingleVideoInfo),
    Playlist(PlaylistInfo),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadRequest {
    pub url: String,
    pub title: String,
    pub thumbnail: String,
    pub channel: String,
    pub duration_str: String,
    pub mode: String, // "video_audio" | "audio_only"
    pub format_id: Option<String>,
    pub container: String, // "mp4" | "mkv" | "webm" | "mp3" | "m4a" | "opus"
    pub video_codec: String,
    pub audio_codec: String,
    #[serde(default)]
    pub quality_label: String,
    pub audio_track_ids: Vec<String>,
    pub subtitle_mode: String, // "none" | "all" | "selected"
    pub subtitle_langs: Vec<String>,
    pub recode_compatible: bool,
    pub download_thumbnail: bool,
    pub download_separate_mp3: bool,
    #[serde(default)]
    pub sponsorblock_remove: bool,
    #[serde(default)]
    pub skip_intro: bool,
    #[serde(default)]
    pub split_chapters: bool,
    #[serde(default)]
    pub clip_start: Option<String>,
    #[serde(default)]
    pub clip_end: Option<String>,
    pub custom_args: String,
    pub is_live: bool,
    pub allow_metered: bool,
    pub playlist_title: Option<String>,
    #[serde(default)]
    pub is_batch: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClipboardReadyEvent {
    pub url: String,
    pub data: InspectResponse,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadJobState {
    pub job_id: String,
    pub url: String,
    pub title: String,
    pub sanitized_title: String,
    pub thumbnail: String,
    pub channel: String,
    pub duration_str: String,
    pub status: String, // "queued" | "downloading" | "processing" | "completed" | "error" | "cancelled"
    pub progress_pct: f64,
    pub speed: String,
    pub eta: String,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub status_line: String,
    pub format_badge: String,
    pub is_live: bool,
    pub elapsed_str: String,
    pub output_path: Option<String>,
    pub error_summary: Option<String>,
    pub logs: Vec<String>,
    pub request: DownloadRequest,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadProgressEvent {
    pub job_id: String,
    pub status: String,
    pub progress_pct: f64,
    pub speed: String,
    pub eta: String,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub status_line: String,
    pub elapsed_str: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadLogEvent {
    pub job_id: String,
    pub line: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadCompleteEvent {
    pub job_id: String,
    pub title: String,
    pub output_path: String,
    pub file_size: u64,
    pub format_badge: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadErrorEvent {
    pub job_id: String,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadCancelledEvent {
    pub job_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryItem {
    pub id: String,
    pub title: String,
    pub url: String,
    pub thumbnail: String,
    pub channel: String,
    pub duration_str: String,
    pub format_badge: String,
    pub file_path: String,
    pub file_size: u64,
    pub completed_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BinaryInfo {
    pub found: bool,
    pub path: Option<String>,
    pub source: String, // "bundled" | "path" | "missing" | "missing_dlls"
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BinaryStatus {
    pub yt_dlp: BinaryInfo,
    pub ffmpeg: BinaryInfo,
    pub ffprobe: BinaryInfo,
    pub aria2c: BinaryInfo,
    pub js_runtime: Option<String>,
    pub js_runtime_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SystemStatus {
    pub metered: bool,
    pub free_bytes: u64,
    pub binaries: BinaryStatus,
    pub hw_encoder: String,
}
