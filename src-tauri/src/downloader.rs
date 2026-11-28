use crate::antibot;
use crate::inspect::resolve_js_runtime_args;
use crate::models::{
    AppSettings, BinaryStatus, DownloadCancelledEvent, DownloadCompleteEvent, DownloadErrorEvent,
    DownloadJobState, DownloadLogEvent, DownloadProgressEvent, DownloadRequest, HistoryItem,
};
use crate::process::{spawn_and_attach, JobManager};
use crate::storage::Storage;
use crate::system::{get_free_space_bytes, is_metered_network, resolve_binaries, MIN_FREE_BYTES};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter};
use tokio::io::{AsyncRead, AsyncReadExt, BufReader};
use tokio::sync::{OwnedSemaphorePermit, RwLock, Semaphore};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const PROGRESS_TEMPLATE: &str = "download:VLOADER_PROG:%(progress._percent_str)s|%(progress._speed_str)s|%(progress._eta_str)s|%(progress.downloaded_bytes)s|%(progress.total_bytes)s|%(progress.total_bytes_estimate)s";

pub struct DownloadManager {
    jobs: RwLock<HashMap<String, DownloadJobState>>,
    job_order: RwLock<Vec<String>>,
    tokens: RwLock<HashMap<String, CancellationToken>>,
    network_semaphore: RwLock<Arc<Semaphore>>,
    youtube_semaphore: Arc<Semaphore>,
    ffmpeg_semaphore: Arc<Semaphore>,
    active_count: AtomicUsize,
}

struct NetworkPermits {
    _net: Option<OwnedSemaphorePermit>,
    _yt: Option<OwnedSemaphorePermit>,
}

impl NetworkPermits {
    fn release(&mut self) {
        self._net = None;
        self._yt = None;
    }
}

#[derive(Debug, Clone)]
struct DownloadedStream {
    vcodec: String,
    acodec: String,
    path: PathBuf,
}

impl DownloadManager {
    pub fn new(initial_concurrency: usize) -> Self {
        Self {
            jobs: RwLock::new(HashMap::new()),
            job_order: RwLock::new(Vec::new()),
            tokens: RwLock::new(HashMap::new()),
            network_semaphore: RwLock::new(Arc::new(Semaphore::new(
                initial_concurrency.clamp(1, 5),
            ))),
            youtube_semaphore: Arc::new(Semaphore::new(2)),
            ffmpeg_semaphore: Arc::new(Semaphore::new(2)),
            active_count: AtomicUsize::new(0),
        }
    }

    pub async fn update_concurrency(&self, concurrency: usize) {
        let mut sem = self.network_semaphore.write().await;
        *sem = Arc::new(Semaphore::new(concurrency.clamp(1, 5)));
    }

    pub fn active_count(&self) -> usize {
        self.active_count.load(Ordering::Relaxed)
    }

    pub async fn get_jobs(&self) -> Vec<DownloadJobState> {
        let order = self.job_order.read().await;
        let map = self.jobs.read().await;
        order
            .iter()
            .filter_map(|id| map.get(id).cloned())
            .collect()
    }

    pub async fn cancel_all(&self) {
        let tokens: Vec<CancellationToken> = {
            let map = self.tokens.read().await;
            map.values().cloned().collect()
        };
        for t in tokens {
            t.cancel();
        }
    }

    pub async fn pause_job(&self, app: &AppHandle, job_id: &str) -> Result<(), String> {
        if let Some(tok) = self.tokens.write().await.remove(job_id) {
            tok.cancel();
        }

        if let Some(job) = self.jobs.write().await.get_mut(job_id) {
            if matches!(job.status.as_str(), "queued" | "downloading" | "processing") {
                job.status = "paused".to_string();
                job.speed = String::new();
                job.eta = String::new();
                job.status_line = "Paused".to_string();
                emit_progress(app, job);
            }
        }
        Ok(())
    }

    pub async fn cancel_job(&self, app: &AppHandle, job_id: &str) -> Result<(), String> {
        if let Some(tok) = self.tokens.write().await.remove(job_id) {
            tok.cancel();
        }
        self.jobs.write().await.remove(job_id);
        self.job_order.write().await.retain(|id| id != job_id);

        let _ = app.emit(
            "download:cancelled",
            DownloadCancelledEvent {
                job_id: job_id.to_string(),
            },
        );
        Ok(())
    }

    pub async fn retry_job(
        self: &Arc<Self>,
        app: &AppHandle,
        storage: &Arc<Storage>,
        job_manager: &Arc<JobManager>,
        hw_encoder: &str,
        job_id: &str,
    ) -> Result<String, String> {
        let req = {
            let jobs = self.jobs.read().await;
            jobs.get(job_id)
                .map(|j| j.request.clone())
                .ok_or_else(|| "Download job not found.".to_string())?
        };
        self.enqueue_download(
            app.clone(),
            Arc::clone(storage),
            Arc::clone(job_manager),
            hw_encoder.to_string(),
            req,
            Some(job_id.to_string()),
        )
        .await
    }

    pub async fn enqueue_download(
        self: &Arc<Self>,
        app: AppHandle,
        storage: Arc<Storage>,
        job_manager: Arc<JobManager>,
        hw_encoder: String,
        req: DownloadRequest,
        reuse_job_id: Option<String>,
    ) -> Result<String, String> {
        let settings = storage.get_settings().await;
        let binaries = resolve_binaries(&app);
        if !binaries.yt_dlp.found {
            return Err("yt-dlp.exe is missing. Add it to resources/bin or PATH.".to_string());
        }

        // Disk pre-flight check (>= 80 MB)
        let target_dir = resolve_target_dir(&settings, req.playlist_title.as_deref());
        tokio::fs::create_dir_all(&target_dir)
            .await
            .map_err(|e| format!("Cannot create download folder: {e}"))?;

        let free_bytes = get_free_space_bytes(&target_dir.to_string_lossy());
        if free_bytes > 0 && free_bytes < MIN_FREE_BYTES {
            let free_mb = free_bytes / (1024 * 1024);
            return Err(format!(
                "Insufficient disk space ({free_mb} MB free). At least 80 MB is required."
            ));
        }

        // Metered network check
        if is_metered_network() && !req.allow_metered {
            match settings.metered_behavior.as_str() {
                "pause" => {
                    return Err("METERED_PAUSED: Download paused automatically on metered network.".to_string());
                }
                "ask" => {
                    return Err("METERED_ASK: You are on a metered connection. Confirm to proceed.".to_string());
                }
                _ => {}
            }
        }

        let is_reuse = reuse_job_id.is_some();
        let job_id = reuse_job_id.unwrap_or_else(|| Uuid::new_v4().to_string());
        let (sanitized_title, _) = sanitize_filename(&req.title);
        let effective_container = if req.mode == "audio_only" {
            req.container.clone()
        } else if req.audio_track_ids.len() > 1 {
            "mkv".to_string()
        } else {
            req.container.clone()
        };

        let format_badge = if req.mode == "audio_only" {
            format!("Audio · {}", effective_container.to_uppercase())
        } else if !req.quality_label.trim().is_empty() {
            format!(
                "{} · {} · {}",
                req.quality_label.trim(),
                req.video_codec,
                effective_container.to_uppercase()
            )
        } else {
            format!("{} · {}", req.video_codec, effective_container.to_uppercase())
        };

        let prev_progress = if is_reuse {
            self.jobs
                .read()
                .await
                .get(&job_id)
                .map(|j| (j.progress_pct, j.downloaded_bytes, j.total_bytes))
                .unwrap_or((0.0, 0, 0))
        } else {
            (0.0, 0, 0)
        };

        let initial_state = DownloadJobState {
            job_id: job_id.clone(),
            url: req.url.clone(),
            title: req.title.clone(),
            sanitized_title: sanitized_title.clone(),
            thumbnail: req.thumbnail.clone(),
            channel: req.channel.clone(),
            duration_str: req.duration_str.clone(),
            status: "queued".to_string(),
            progress_pct: prev_progress.0,
            speed: String::new(),
            eta: String::new(),
            downloaded_bytes: prev_progress.1,
            total_bytes: prev_progress.2,
            status_line: if prev_progress.0 > 0.0 {
                "Resuming download...".to_string()
            } else {
                "Queued for download...".to_string()
            },
            format_badge,
            is_live: req.is_live,
            elapsed_str: "00:00:00".to_string(),
            output_path: None,
            error_summary: None,
            logs: Vec::new(),
            request: req.clone(),
        };

        {
            let mut jobs = self.jobs.write().await;
            let mut order = self.job_order.write().await;
            if !jobs.contains_key(&job_id) {
                order.insert(0, job_id.clone());
            }
            jobs.insert(job_id.clone(), initial_state.clone());
        }

        let cancel_token = CancellationToken::new();
        self.tokens
            .write()
            .await
            .insert(job_id.clone(), cancel_token.clone());

        emit_progress(&app, &initial_state);

        let manager = Arc::clone(self);
        let net_sem = self.network_semaphore.read().await.clone();
        let yt_sem = if is_youtube_url(&req.url) {
            Some(Arc::clone(&self.youtube_semaphore))
        } else {
            None
        };
        let jid = job_id.clone();

        tokio::spawn(async move {
            // Acquire YouTube domain cap (2 max) BEFORE network slot so non-YouTube jobs can use remaining slots
            let yt_permit = match yt_sem {
                Some(sem) => tokio::select! {
                    _ = cancel_token.cancelled() => return,
                    p = sem.acquire_owned() => match p {
                        Ok(permit) => Some(permit),
                        Err(_) => return,
                    }
                },
                None => None,
            };

            let net_permit = tokio::select! {
                _ = cancel_token.cancelled() => return,
                p = net_sem.acquire_owned() => match p {
                    Ok(permit) => permit,
                    Err(_) => return,
                }
            };

            if cancel_token.is_cancelled() {
                return;
            }

            let permits = NetworkPermits {
                _net: Some(net_permit),
                _yt: yt_permit,
            };

            manager.active_count.fetch_add(1, Ordering::SeqCst);
            let res = run_job(
                &manager,
                &app,
                &storage,
                &job_manager,
                &binaries,
                &settings,
                &hw_encoder,
                &jid,
                &target_dir,
                &cancel_token,
                permits,
            )
            .await;
            manager.active_count.fetch_sub(1, Ordering::SeqCst);

            if let Err(err_msg) = res {
                if cancel_token.is_cancelled() {
                    return;
                }
                manager.tokens.write().await.remove(&jid);
                let mut jobs = manager.jobs.write().await;
                if let Some(job) = jobs.get_mut(&jid) {
                    job.status = "error".to_string();
                    job.status_line = err_msg.clone();
                    job.error_summary = Some(err_msg.clone());
                    emit_progress(&app, job);
                }
                let _ = app.emit(
                    "download:error",
                    DownloadErrorEvent {
                        job_id: jid,
                        summary: err_msg,
                    },
                );
            }
        });

        Ok(job_id)
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_job(
    manager: &DownloadManager,
    app: &AppHandle,
    storage: &Storage,
    job_manager: &JobManager,
    binaries: &BinaryStatus,
    settings: &AppSettings,
    hw_encoder: &str,
    job_id: &str,
    target_dir: &Path,
    cancel: &CancellationToken,
    mut permits: NetworkPermits,
) -> Result<(), String> {
    let job_snapshot = {
        let mut jobs = manager.jobs.write().await;
        let job = jobs
            .get_mut(job_id)
            .ok_or_else(|| "Job disappeared".to_string())?;
        job.status = "downloading".to_string();
        job.status_line = "Initializing download...".to_string();
        emit_progress(app, job);
        job.clone()
    };

    let req = &job_snapshot.request;
    let ytdlp = binaries
        .yt_dlp
        .path
        .as_deref()
        .ok_or_else(|| "yt-dlp binary missing".to_string())?;

    let container = if req.mode == "audio_only" {
        req.container.to_lowercase()
    } else if req.audio_track_ids.len() > 1 {
        "mkv".to_string()
    } else {
        req.container.to_lowercase()
    };

    let decoupled = can_decouple_ffmpeg(req, binaries);
    let output_path = build_safe_output_path(target_dir, &job_snapshot.sanitized_title, &container);
    let output_stem_path = output_path.with_extension("");
    let raw_prefix = format!("{}.__vloader_{}", output_stem_path.display(), &job_id[..8.min(job_id.len())]);
    let output_template = if decoupled {
        format!("{raw_prefix}.f%(format_id)s.%(ext)s")
    } else {
        format!("{}.%(ext)s", output_stem_path.display())
    };

    let mut active_req = req.clone();
    let default_auth = antibot::resolve_auth_args(settings);
    let (mut success, mut exit_code, mut detected_final_path, mut raw_streams) = execute_ytdlp_pass(
        manager,
        app,
        job_manager,
        binaries,
        settings,
        hw_encoder,
        job_id,
        &active_req,
        &container,
        &output_template,
        &default_auth,
        &[],
        decoupled,
        cancel,
    )
    .await?;

    if cancel.is_cancelled() {
        return Ok(());
    }

    // Multistage anti-bot cascade (most automated -> least automated)
    if !success {
        let log_snapshot = {
            let jobs = manager.jobs.read().await;
            jobs.get(job_id).map(|j| j.logs.join("\n")).unwrap_or_default()
        };
        let hit_bot_or_cookie = antibot::is_bot_challenge_error(&log_snapshot)
            || antibot::is_cookie_db_error(&log_snapshot);

        if hit_bot_or_cookie {
            let mut tried_stages: Vec<String> = Vec::new();
            let mut saw_cookie_lock = antibot::is_cookie_db_error(&log_snapshot);
            let mut saw_bot_gate = antibot::is_bot_challenge_error(&log_snapshot);
            let stage1_auth = if saw_cookie_lock {
                Vec::new()
            } else {
                default_auth.clone()
            };

            // Stage 1: IPv4 route & alternate player clients
            for (label, client_args) in antibot::client_fallback_variants() {
                if cancel.is_cancelled() {
                    return Ok(());
                }
                tried_stages.push(label.to_string());
                update_job_status_notice(
                    manager,
                    app,
                    job_id,
                    &format!("Retrying with {label}..."),
                    &format!("[Vloader] Retrying download with {label}..."),
                )
                .await;

                let res = execute_ytdlp_pass(
                    manager,
                    app,
                    job_manager,
                    binaries,
                    settings,
                    hw_encoder,
                    job_id,
                    &active_req,
                    &container,
                    &output_template,
                    &stage1_auth,
                    &client_args,
                    decoupled,
                    cancel,
                )
                .await?;
                success = res.0;
                exit_code = res.1;
                if res.2.is_some() {
                    detected_final_path = res.2;
                }
                if !res.3.is_empty() {
                    raw_streams = res.3;
                }
                if success {
                    if client_args.iter().any(|a| a == "--force-ipv4") {
                        antibot::set_prefer_ipv4(true);
                    }
                    break;
                }
                if cancel.is_cancelled() {
                    return Ok(());
                }
                let latest = {
                    let jobs = manager.jobs.read().await;
                    jobs.get(job_id).map(|j| j.logs.join("\n")).unwrap_or_default()
                };
                if antibot::is_bot_challenge_error(&latest) {
                    saw_bot_gate = true;
                }
            }

            // Stage 2: Auto-probe verified local browser cookie stores (with IPv4)
            if !success && !cancel.is_cancelled() && settings.cookies_file.trim().is_empty() {
                let ipv4_flag = vec!["--force-ipv4".to_string()];
                for (browser_label, browser_auth) in
                    antibot::detect_available_browser_cookies(&settings.cookie_browser)
                {
                    if cancel.is_cancelled() {
                        return Ok(());
                    }
                    tried_stages.push(browser_label.clone());
                    update_job_status_notice(
                        manager,
                        app,
                        job_id,
                        &format!("Trying {browser_label} cookies..."),
                        &format!("[Vloader] Trying {browser_label} session cookies..."),
                    )
                    .await;

                    let res = execute_ytdlp_pass(
                        manager,
                        app,
                        job_manager,
                        binaries,
                        settings,
                        hw_encoder,
                        job_id,
                        &active_req,
                        &container,
                        &output_template,
                        &browser_auth,
                        &ipv4_flag,
                        decoupled,
                        cancel,
                    )
                    .await?;
                    success = res.0;
                    exit_code = res.1;
                    if res.2.is_some() {
                        detected_final_path = res.2;
                    }
                    if !res.3.is_empty() {
                        raw_streams = res.3;
                    }
                    if success {
                        antibot::set_prefer_ipv4(true);
                        break;
                    }
                    if cancel.is_cancelled() {
                        return Ok(());
                    }
                    let jobs = manager.jobs.read().await;
                    if let Some(j) = jobs.get(job_id) {
                        let joined = j.logs.join("\n");
                        if antibot::is_cookie_db_error(&joined) {
                            saw_cookie_lock = true;
                        }
                        if antibot::is_bot_challenge_error(&joined) {
                            saw_bot_gate = true;
                        }
                    }
                }
            }

            if !success && !cancel.is_cancelled() && saw_bot_gate {
                return Err(antibot::format_bot_gate_error(&tried_stages, saw_cookie_lock));
            }
        }
    }

    // If YouTube rate-limited subtitle download (HTTP 429), automatically retry without subtitles
    if !success && active_req.subtitle_mode != "none" {
        let hit_sub_rate_limit = {
            let jobs = manager.jobs.read().await;
            jobs.get(job_id)
                .map(|j| {
                    j.logs.iter().any(|l| {
                        l.contains("Unable to download video subtitles")
                            || (l.contains("HTTP Error 429") && l.to_lowercase().contains("subtitle"))
                    })
                })
                .unwrap_or(false)
        };

        if hit_sub_rate_limit {
            update_job_status_notice(
                manager,
                app,
                job_id,
                "Subtitles rate-limited (429); retrying video...",
                "[Vloader] Subtitle download rate-limited (HTTP 429). Retrying without subtitles...",
            )
            .await;

            active_req.subtitle_mode = "none".to_string();
            active_req.subtitle_langs.clear();
            let retry_res = execute_ytdlp_pass(
                manager,
                app,
                job_manager,
                binaries,
                settings,
                hw_encoder,
                job_id,
                &active_req,
                &container,
                &output_template,
                &default_auth,
                &[],
                decoupled,
                cancel,
            )
            .await?;
            success = retry_res.0;
            exit_code = retry_res.1;
            if retry_res.2.is_some() {
                detected_final_path = retry_res.2;
            }
            if !retry_res.3.is_empty() {
                raw_streams = retry_res.3;
            }
        }
    }

    if cancel.is_cancelled() {
        return Ok(());
    }

    if !success {
        permits.release();
        let summary = {
            let jobs = manager.jobs.read().await;
            jobs.get(job_id)
                .and_then(|j| {
                    j.logs
                        .iter()
                        .rev()
                        .find(|l| l.contains("ERROR:"))
                        .cloned()
                })
                .unwrap_or_else(|| format!("yt-dlp exited with code {exit_code}"))
        };
        return Err(summary);
    }

    // Stage 1 network download finished -> immediately release network & domain slots!
    permits.release();

    // Stage 2: Local FFmpeg post-processing pool (2 workers)
    if decoupled {
        if let Some(j) = manager.jobs.write().await.get_mut(job_id) {
            j.status = "processing".to_string();
            j.speed = String::new();
            j.eta = String::new();
            j.progress_pct = 100.0;
            j.status_line = "Merging & optimizing with FFmpeg...".to_string();
            emit_progress(app, j);
        }

        let _ffmpeg_permit = tokio::select! {
            _ = cancel.cancelled() => {
                cleanup_raw_files(&raw_prefix);
                return Ok(());
            }
            p = manager.ffmpeg_semaphore.clone().acquire_owned() => match p {
                Ok(permit) => permit,
                Err(_) => return Err("FFmpeg pool closed".to_string()),
            }
        };

        if cancel.is_cancelled() {
            cleanup_raw_files(&raw_prefix);
            return Ok(());
        }

        run_ffmpeg_postprocess(
            manager,
            app,
            job_manager,
            binaries,
            hw_encoder,
            job_id,
            &active_req,
            &container,
            &raw_prefix,
            &raw_streams,
            &output_path,
            cancel,
        )
        .await?;
        detected_final_path = Some(output_path.to_string_lossy().to_string());
    }

    // Separate MP3 pass if requested in video_audio mode
    if req.mode != "audio_only" && req.download_separate_mp3 {
        if let Some(j) = manager.jobs.write().await.get_mut(job_id) {
            j.status = "processing".to_string();
            j.status_line = "Extracting separate MP3 audio track...".to_string();
            emit_progress(app, j);
        }
        let mp3_path = build_safe_output_path(target_dir, &job_snapshot.sanitized_title, "mp3");
        if decoupled && output_path.exists() {
            if let Some(ffmpeg) = binaries.ffmpeg.path.as_deref() {
                let _ffmpeg_permit = manager.ffmpeg_semaphore.clone().acquire_owned().await.ok();
                let mp3_args = vec![
                    "-y".to_string(),
                    "-i".to_string(),
                    output_path.to_string_lossy().to_string(),
                    "-vn".to_string(),
                    "-c:a".to_string(),
                    "libmp3lame".to_string(),
                    "-q:a".to_string(),
                    "0".to_string(),
                    mp3_path.to_string_lossy().to_string(),
                ];
                let _ = crate::process::run_hidden_capture(job_manager, ffmpeg, &mp3_args).await;
            }
        } else {
            let mp3_tmpl = format!("{}.%(ext)s", mp3_path.with_extension("").display());
            let mut mp3_args = vec![
                "--newline".to_string(),
                "--no-warnings".to_string(),
                "-x".to_string(),
                "--audio-format".to_string(),
                "mp3".to_string(),
                "--audio-quality".to_string(),
                "0".to_string(),
                "-o".to_string(),
                mp3_tmpl,
            ];
            mp3_args.extend(antibot::resolve_auth_args(settings));
            mp3_args.extend(resolve_js_runtime_args(binaries));
            if let Some(ffmpeg_path) = &binaries.ffmpeg.path {
                if let Some(parent) = Path::new(ffmpeg_path).parent() {
                    mp3_args.push("--ffmpeg-location".to_string());
                    mp3_args.push(parent.to_string_lossy().to_string());
                }
            }
            mp3_args.push(req.url.clone());
            let _ = crate::process::run_hidden_capture(job_manager, ytdlp, &mp3_args).await;
        }
    }

    let final_path = detected_final_path
        .map(PathBuf::from)
        .filter(|p| p.exists())
        .or_else(|| {
            if output_path.exists() {
                Some(output_path.clone())
            } else {
                find_written_file_by_stem(&output_stem_path)
            }
        })
        .unwrap_or_else(|| output_path.clone());

    let file_size = wait_for_file_size(&final_path).await;
    let final_path_str = normalize_output_path(&final_path);

    let format_badge = {
        let mut jobs = manager.jobs.write().await;
        let job = jobs
            .get_mut(job_id)
            .ok_or_else(|| "Job disappeared".to_string())?;
        job.status = "completed".to_string();
        job.progress_pct = 100.0;
        job.eta = "00:00".to_string();
        job.status_line = "Completed".to_string();
        job.output_path = Some(final_path_str.clone());
        emit_progress(app, job);
        job.format_badge.clone()
    };

    // Remove completed job from active queue so Active Downloads only retains in-flight/paused/failed items
    manager.tokens.write().await.remove(job_id);
    manager.jobs.write().await.remove(job_id);
    manager.job_order.write().await.retain(|id| id != job_id);

    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    let history_item = HistoryItem {
        id: Uuid::new_v4().to_string(),
        title: job_snapshot.title.clone(),
        url: req.url.clone(),
        thumbnail: job_snapshot.thumbnail.clone(),
        channel: job_snapshot.channel.clone(),
        duration_str: job_snapshot.duration_str.clone(),
        format_badge: format_badge.clone(),
        file_path: final_path_str.clone(),
        file_size,
        completed_at: now_secs,
    };
    let _ = storage.add_history_item(history_item).await;

    let _ = app.emit(
        "download:complete",
        DownloadCompleteEvent {
            job_id: job_id.to_string(),
            title: job_snapshot.title.clone(),
            output_path: final_path_str,
            file_size,
            format_badge: format_badge.clone(),
        },
    );

    let notify_title = job_snapshot.title;
    let notify_badge = format_badge;
    tokio::task::spawn_blocking(move || {
        crate::system::notify_download_complete(&notify_title, &notify_badge);
    });

    Ok(())
}

async fn update_job_status_notice(
    manager: &DownloadManager,
    app: &AppHandle,
    job_id: &str,
    status_line: &str,
    log_line: &str,
) {
    if let Some(job) = manager.jobs.write().await.get_mut(job_id) {
        job.logs.push(log_line.to_string());
        job.status = "downloading".to_string();
        job.status_line = status_line.to_string();
        emit_progress(app, job);
    }
    let _ = app.emit(
        "download:log",
        DownloadLogEvent {
            job_id: job_id.to_string(),
            line: log_line.to_string(),
        },
    );
}

#[allow(clippy::too_many_arguments)]
async fn execute_ytdlp_pass(
    manager: &DownloadManager,
    app: &AppHandle,
    job_manager: &JobManager,
    binaries: &BinaryStatus,
    settings: &AppSettings,
    hw_encoder: &str,
    job_id: &str,
    req: &DownloadRequest,
    container: &str,
    output_template: &str,
    auth_args: &[String],
    extra_args: &[String],
    decoupled: bool,
    cancel: &CancellationToken,
) -> Result<(bool, i32, Option<String>, Vec<DownloadedStream>), String> {
    let ytdlp = binaries
        .yt_dlp
        .path
        .as_deref()
        .ok_or_else(|| "yt-dlp binary missing".to_string())?;

    let mut args = build_ytdlp_args(
        req,
        settings,
        binaries,
        hw_encoder,
        container,
        output_template,
        auth_args,
        extra_args,
        decoupled,
    );

    if !decoupled {
        if let Some(ffmpeg_path) = &binaries.ffmpeg.path {
            if let Some(parent) = Path::new(ffmpeg_path).parent() {
                args.push("--ffmpeg-location".to_string());
                args.push(parent.to_string_lossy().to_string());
            }
        }
    }

    args.push(req.url.clone());

    let mut child = spawn_and_attach(job_manager, ytdlp, &args)?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    let started_at = Instant::now();
    let mut detected_final_path: Option<String> = None;
    let mut raw_streams: Vec<DownloadedStream> = Vec::new();

    let mut stdout_reader = stdout.map(BufReader::new);
    let mut stderr_reader = stderr.map(BufReader::new);
    let mut stdout_done = stdout_reader.is_none();
    let mut stderr_done = stderr_reader.is_none();

    while !stdout_done || !stderr_done {
        tokio::select! {
            _ = cancel.cancelled() => {
                let _ = child.kill().await;
                return Ok((false, -1, None, Vec::new()));
            }
            line_res = async {
                match stdout_reader.as_mut() {
                    Some(r) => next_cr_lf_line(r).await,
                    None => std::future::pending().await,
                }
            }, if !stdout_done => {
                match line_res {
                    Ok(Some(line)) => {
                        match handle_output_line(manager, app, job_id, &line, started_at).await {
                            Some(LineCapture::FinalPath(p)) => detected_final_path = Some(p),
                            Some(LineCapture::Stream(s)) => raw_streams.push(s),
                            None => {}
                        }
                    }
                    _ => stdout_done = true,
                }
            }
            line_res = async {
                match stderr_reader.as_mut() {
                    Some(r) => next_cr_lf_line(r).await,
                    None => std::future::pending().await,
                }
            }, if !stderr_done => {
                match line_res {
                    Ok(Some(line)) => {
                        let _ = handle_output_line(manager, app, job_id, &line, started_at).await;
                    }
                    _ => stderr_done = true,
                }
            }
        }
    }

    let status = child
        .wait()
        .await
        .map_err(|e| format!("Failed waiting for yt-dlp: {e}"))?;

    Ok((
        status.success(),
        status.code().unwrap_or(-1),
        detected_final_path,
        raw_streams,
    ))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_ytdlp_args(
    req: &DownloadRequest,
    settings: &AppSettings,
    binaries: &BinaryStatus,
    hw_encoder: &str,
    container: &str,
    output_template: &str,
    auth_args: &[String],
    extra_args: &[String],
    decoupled: bool,
) -> Vec<String> {
    let mut custom_tokens = sanitize_custom_args(tokenize_custom_args(&settings.custom_ytdlp_args));
    custom_tokens.extend(sanitize_custom_args(tokenize_custom_args(&req.custom_args)));

    let mut args = vec![
        "--newline".to_string(),
        "--no-quiet".to_string(),
        "--progress".to_string(),
        "--progress-delta".to_string(),
        "0.1".to_string(),
        "--continue".to_string(),
        "--no-warnings".to_string(),
        "--no-simulate".to_string(),
        "--progress-template".to_string(),
        PROGRESS_TEMPLATE.to_string(),
        "--print".to_string(),
        if decoupled {
            "after_move:VLOADER_STREAM:%(vcodec)s|%(acodec)s|%(filepath)s".to_string()
        } else {
            "after_move:VLOADER_FINAL_PATH:%(filepath)s".to_string()
        },
        "-o".to_string(),
        output_template.to_string(),
    ];

    // Tuned throughput & anti-throttle flags (unless explicitly overridden by user custom flags)
    if !has_any_flag(&custom_tokens, &["--concurrent-fragments", "-N"]) {
        args.push("--concurrent-fragments".to_string());
        args.push(settings.concurrent_fragments.clamp(1, 8).to_string());
    }
    if !has_any_flag(&custom_tokens, &["--http-chunk-size"]) {
        args.push("--http-chunk-size".to_string());
        args.push("10M".to_string());
    }
    if !has_any_flag(&custom_tokens, &["--throttled-rate"]) {
        args.push("--throttled-rate".to_string());
        args.push("150K".to_string());
    }
    if !has_any_flag(&custom_tokens, &["--retries", "-R"]) {
        args.push("--retries".to_string());
        args.push("10".to_string());
    }
    if !has_any_flag(&custom_tokens, &["--fragment-retries"]) {
        args.push("--fragment-retries".to_string());
        args.push("10".to_string());
    }

    // Playlist & batch jitter guardrail
    if req.is_batch || req.playlist_title.is_some() {
        if !has_any_flag(&custom_tokens, &["--sleep-requests"]) {
            args.push("--sleep-requests".to_string());
            args.push("1".to_string());
        }
        if !has_any_flag(&custom_tokens, &["--min-sleep-interval"]) {
            args.push("--min-sleep-interval".to_string());
            args.push("2".to_string());
        }
        if !has_any_flag(&custom_tokens, &["--max-sleep-interval"]) {
            args.push("--max-sleep-interval".to_string());
            args.push("5".to_string());
        }
    }

    // Optional aria2c multi-connection accelerator (non-HLS/non-DASH HTTP streams)
    if settings.use_aria2c
        && binaries.aria2c.found
        && !req.is_live
        && !is_hls_or_dash_url(&req.url)
        && !has_any_flag(&custom_tokens, &["--downloader", "--external-downloader"])
    {
        args.push("--downloader".to_string());
        args.push("aria2c".to_string());
        if !has_any_flag(
            &custom_tokens,
            &["--downloader-args", "--external-downloader-args"],
        ) {
            args.push("--downloader-args".to_string());
            args.push("aria2c:-x 8 -s 8 -k 1M --min-split-size=1M".to_string());
        }
    }

    args.extend(auth_args.iter().cloned());
    args.extend(extra_args.iter().cloned());

    // IPv4 routing toggle (default true, unless overridden by extra_args or custom flags)
    if (settings.force_ipv4 || antibot::prefer_ipv4())
        && !extra_args
            .iter()
            .any(|a| a == "--force-ipv4" || a == "-4" || a == "--force-ipv6" || a == "-6")
        && !has_any_flag(
            &custom_tokens,
            &["--force-ipv4", "-4", "--force-ipv6", "-6"],
        )
    {
        args.push("--force-ipv4".to_string());
    }
    args.extend(resolve_js_runtime_args(binaries));

    if req.mode == "audio_only" {
        if !decoupled {
            args.push("-x".to_string());
            args.push("--audio-format".to_string());
            args.push(container.to_string());
            args.push("--audio-quality".to_string());
            args.push("0".to_string());
        }
        if let Some(fid) = &req.format_id {
            if !fid.is_empty() {
                args.push("-f".to_string());
                args.push(format!("{fid}/bestaudio/best"));
            } else if decoupled {
                args.push("-f".to_string());
                args.push("bestaudio/best".to_string());
            }
        } else if decoupled {
            args.push("-f".to_string());
            args.push("bestaudio/best".to_string());
        }
    } else {
        let has_ffmpeg = binaries.ffmpeg.found;
        let sep = if decoupled { "," } else { "+" };
        let format_selector = if !has_ffmpeg {
            if let Some(fid) = &req.format_id {
                if !fid.is_empty() && req.audio_codec != "none" {
                    format!("{fid}/best[ext=mp4]/best")
                } else {
                    "best[ext=mp4]/best".to_string()
                }
            } else {
                "best[ext=mp4]/best".to_string()
            }
        } else if req.audio_track_ids.len() > 1 {
            if !decoupled {
                args.push("--audio-multistreams".to_string());
            }
            let base_v = req.format_id.as_deref().unwrap_or("bestvideo");
            format!("{base_v}{sep}{}", req.audio_track_ids.join(sep))
        } else if let Some(fid) = &req.format_id {
            if !fid.is_empty() {
                if let Some(aid) = req.audio_track_ids.first() {
                    format!("{fid}{sep}{aid}/{fid}{sep}bestaudio[ext=m4a]/{fid}{sep}bestaudio/bestvideo{sep}bestaudio/best")
                } else if req.audio_codec != "none" && req.audio_codec != "Best" {
                    format!("{fid}/bestvideo{sep}bestaudio/best")
                } else {
                    format!("{fid}{sep}bestaudio[ext=m4a]/{fid}{sep}bestaudio/bestvideo{sep}bestaudio/best")
                }
            } else {
                format!("bestvideo{sep}bestaudio[ext=m4a]/bestvideo{sep}bestaudio/best[ext=mp4]/best")
            }
        } else {
            format!("bestvideo{sep}bestaudio[ext=m4a]/bestvideo{sep}bestaudio/best[ext=mp4]/best")
        };

        args.push("-f".to_string());
        args.push(format_selector);

        if has_ffmpeg && !decoupled {
            if req.recode_compatible {
                args.push("--recode-video".to_string());
                args.push("mp4".to_string());
                args.push("--postprocessor-args".to_string());
                args.push(format!(
                    "VideoConvertor:-c:v {hw_encoder} -c:a aac -b:a 192k -movflags +faststart"
                ));
            } else {
                args.push("--merge-output-format".to_string());
                args.push(container.to_string());

                let a_lower = req.audio_codec.to_lowercase();
                let needs_mp4_audio_transcode =
                    container == "mp4" && a_lower != "aac" && a_lower != "mp3";
                if needs_mp4_audio_transcode {
                    args.push("--postprocessor-args".to_string());
                    args.push(
                        "Merger+ffmpeg:-c:v copy -c:a aac -b:a 192k -movflags +faststart"
                            .to_string(),
                    );
                }
            }
        }
    }

    match req.subtitle_mode.as_str() {
        "all" => {
            args.push("--write-subs".to_string());
            args.push("--write-auto-subs".to_string());
            args.push("--sleep-subtitles".to_string());
            args.push("2".to_string());
            if binaries.ffmpeg.found && !decoupled {
                args.push("--embed-subs".to_string());
            }
        }
        "selected" if !req.subtitle_langs.is_empty() => {
            args.push("--write-subs".to_string());
            args.push("--write-auto-subs".to_string());
            args.push("--sleep-subtitles".to_string());
            args.push("2".to_string());
            args.push("--sub-langs".to_string());
            args.push(req.subtitle_langs.join(","));
            if binaries.ffmpeg.found && !decoupled {
                args.push("--embed-subs".to_string());
            }
        }
        _ => {}
    }

    if req.download_thumbnail {
        args.push("--write-thumbnail".to_string());
        if !decoupled {
            args.push("--embed-thumbnail".to_string());
        }
    }

    if !decoupled {
        // Always embed rich metadata (title, description, URL/purl, uploader, chapters)
        args.push("--embed-metadata".to_string());
    }

    // SponsorBlock & Skip Intro/Outro
    let mut sb_cats: Vec<&str> = Vec::new();
    if req.sponsorblock_remove {
        sb_cats.push("sponsor");
        sb_cats.push("selfpromo");
        sb_cats.push("interaction");
    }
    if req.skip_intro {
        sb_cats.push("intro");
        sb_cats.push("outro");
        sb_cats.push("preview");
    }
    if !sb_cats.is_empty() {
        args.push("--sponsorblock-remove".to_string());
        args.push(sb_cats.join(","));
    }

    // Split video into chapter files
    if req.split_chapters {
        args.push("--split-chapters".to_string());
    }

    // Clip trimming (--download-sections "*start-end")
    let start_trim = req.clip_start.as_deref().map(str::trim).unwrap_or("");
    let end_trim = req.clip_end.as_deref().map(str::trim).unwrap_or("");
    if !start_trim.is_empty() || !end_trim.is_empty() {
        let s = if start_trim.is_empty() { "0" } else { start_trim };
        let e = if end_trim.is_empty() { "inf" } else { end_trim };
        args.push("--download-sections".to_string());
        args.push(format!("*{s}-{e}"));
        args.push("--force-keyframes-at-cuts".to_string());
    }

    args.extend(custom_tokens);

    args
}

enum LineCapture {
    FinalPath(String),
    Stream(DownloadedStream),
}

async fn handle_output_line(
    manager: &DownloadManager,
    app: &AppHandle,
    job_id: &str,
    raw_line: &str,
    started_at: Instant,
) -> Option<LineCapture> {
    let line = raw_line.trim();
    if line.is_empty() {
        return None;
    }

    if let Some(final_path) = line.strip_prefix("VLOADER_FINAL_PATH:") {
        return Some(LineCapture::FinalPath(final_path.trim().to_string()));
    }

    if let Some(stream_info) = line.strip_prefix("VLOADER_STREAM:") {
        let parts: Vec<&str> = stream_info.splitn(3, '|').collect();
        if parts.len() == 3 {
            return Some(LineCapture::Stream(DownloadedStream {
                vcodec: parts[0].trim().to_string(),
                acodec: parts[1].trim().to_string(),
                path: PathBuf::from(parts[2].trim()),
            }));
        }
    }

    if let Some(payload) = line.strip_prefix("VLOADER_PROG:") {
        let parts: Vec<&str> = payload.split('|').collect();
        if parts.len() >= 6 {
            let downloaded = parts[3].trim().parse::<u64>().unwrap_or(0);
            let total = parts[4]
                .trim()
                .parse::<u64>()
                .ok()
                .or_else(|| parts[5].trim().parse::<u64>().ok())
                .unwrap_or(0);
            let parsed_pct = parts[0]
                .trim()
                .trim_end_matches('%')
                .trim()
                .parse::<f64>()
                .ok();
            let pct = parsed_pct
                .unwrap_or_else(|| {
                    if total > 0 {
                        (downloaded as f64 / total as f64) * 100.0
                    } else {
                        0.0
                    }
                })
                .clamp(0.0, 100.0);
            let speed = clean_na(parts[1]);
            let eta = clean_na(parts[2]);

            let elapsed = started_at.elapsed().as_secs();
            let elapsed_str = format!(
                "{:02}:{:02}:{:02}",
                elapsed / 3600,
                (elapsed % 3600) / 60,
                elapsed % 60
            );

            let mut jobs = manager.jobs.write().await;
            if let Some(job) = jobs.get_mut(job_id) {
                job.status = "downloading".to_string();
                job.progress_pct = pct;
                job.speed = speed;
                job.eta = eta;
                job.downloaded_bytes = downloaded;
                job.total_bytes = total;
                job.elapsed_str = elapsed_str;
                job.status_line = if job.is_live {
                    format!("Recording livestream ({})...", job.elapsed_str)
                } else {
                    format!("Downloading media ({:.1}%)...", pct)
                };
                emit_progress(app, job);
            }
            return None;
        }
    }

    let friendly = simplify_status_line(line);
    {
        let mut jobs = manager.jobs.write().await;
        if let Some(job) = jobs.get_mut(job_id) {
            if job.logs.len() >= 800 {
                job.logs.remove(0);
            }
            job.logs.push(line.to_string());
            if let Some(msg) = friendly {
                if msg.contains("Merging") || msg.contains("Converting") || msg.contains("Embedding")
                {
                    job.status = "processing".to_string();
                }
                job.status_line = msg;
                emit_progress(app, job);
            }
        }
    }

    let _ = app.emit(
        "download:log",
        DownloadLogEvent {
            job_id: job_id.to_string(),
            line: line.to_string(),
        },
    );

    None
}

async fn next_cr_lf_line<R: AsyncRead + Unpin>(reader: &mut BufReader<R>) -> std::io::Result<Option<String>> {
    let mut buf = Vec::with_capacity(256);
    let mut byte = [0u8; 1];
    loop {
        match reader.read(&mut byte).await {
            Ok(0) => {
                if buf.is_empty() {
                    return Ok(None);
                }
                return Ok(Some(String::from_utf8_lossy(&buf).to_string()));
            }
            Ok(_) => {
                if byte[0] == b'\n' || byte[0] == b'\r' {
                    if !buf.is_empty() {
                        return Ok(Some(String::from_utf8_lossy(&buf).to_string()));
                    }
                    continue;
                }
                buf.push(byte[0]);
                if buf.len() >= 16_384 {
                    return Ok(Some(String::from_utf8_lossy(&buf).to_string()));
                }
            }
            Err(e) => return Err(e),
        }
    }
}

pub async fn download_thumbnail_only(
    app: &AppHandle,
    storage: &Storage,
    job_manager: &JobManager,
    url: &str,
    title: &str,
    thumbnail_url: &str,
) -> Result<String, String> {
    let settings = storage.get_settings().await;
    let dir = PathBuf::from(&settings.download_dir);
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|e| format!("Failed to create download folder: {e}"))?;

    let (safe_stem, _) = sanitize_filename(title);
    let binaries = resolve_binaries(app);

    if let Some(ytdlp) = binaries.yt_dlp.path.as_deref() {
        let out_path = build_safe_output_path(&dir, &safe_stem, "jpg");
        let stem_tmpl = format!("{}.%(ext)s", out_path.with_extension("").display());
        let mut args = vec![
            "--skip-download".to_string(),
            "--no-warnings".to_string(),
            "--write-thumbnail".to_string(),
            "-o".to_string(),
            stem_tmpl.clone(),
        ];
        if binaries.ffmpeg.found {
            args.push("--convert-thumbnails".to_string());
            args.push("jpg".to_string());
            if let Some(ffmpeg_path) = &binaries.ffmpeg.path {
                if let Some(parent) = Path::new(ffmpeg_path).parent() {
                    args.push("--ffmpeg-location".to_string());
                    args.push(parent.to_string_lossy().to_string());
                }
            }
        }
        args.extend(antibot::resolve_auth_args(&settings));
        args.extend(resolve_js_runtime_args(&binaries));
        args.push(url.to_string());

        if let Ok((0, _, _)) = crate::process::run_hidden_capture(job_manager, ytdlp, &args).await {
            if out_path.exists() {
                return Ok(normalize_output_path(&out_path));
            }
            if let Some(found) = find_written_file_by_stem(&out_path.with_extension("")) {
                return Ok(normalize_output_path(&found));
            }
        }
    }

    if thumbnail_url.trim().is_empty() {
        return Err("Could not download thumbnail.".to_string());
    }

    let resp = reqwest::get(thumbnail_url)
        .await
        .map_err(|e| format!("Failed to fetch thumbnail: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Thumbnail HTTP {}", resp.status()));
    }
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("Failed reading thumbnail: {e}"))?;
    let ext = if thumbnail_url.contains(".webp") {
        "webp"
    } else if thumbnail_url.contains(".png") {
        "png"
    } else {
        "jpg"
    };
    let out_path = build_safe_output_path(&dir, &safe_stem, ext);
    tokio::fs::write(&out_path, &bytes)
        .await
        .map_err(|e| format!("Failed to save thumbnail: {e}"))?;
    Ok(normalize_output_path(&out_path))
}

pub async fn download_subtitles_only(
    app: &AppHandle,
    storage: &Storage,
    job_manager: &JobManager,
    url: &str,
    title: &str,
    subtitle_mode: &str,
    subtitle_langs: &[String],
) -> Result<String, String> {
    let settings = storage.get_settings().await;
    let binaries = resolve_binaries(app);
    let ytdlp = binaries
        .yt_dlp
        .path
        .as_deref()
        .ok_or_else(|| "yt-dlp.exe is missing.".to_string())?;

    let dir = PathBuf::from(&settings.download_dir);
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|e| format!("Failed to create download folder: {e}"))?;

    let (safe_stem, _) = sanitize_filename(title);
    let out_path = build_safe_output_path(&dir, &safe_stem, "srt");
    let stem_tmpl = format!("{}.%(ext)s", out_path.with_extension("").display());

    let mut args = vec![
        "--skip-download".to_string(),
        "--no-warnings".to_string(),
        "--write-subs".to_string(),
        "--write-auto-subs".to_string(),
        "--sub-format".to_string(),
        "srt/vtt/best".to_string(),
        "--sleep-subtitles".to_string(),
        "2".to_string(),
        "-o".to_string(),
        stem_tmpl,
    ];

    if subtitle_mode == "all" {
        args.push("--all-subs".to_string());
    } else if !subtitle_langs.is_empty() {
        args.push("--sub-langs".to_string());
        args.push(subtitle_langs.join(","));
    } else {
        args.push("--sub-langs".to_string());
        args.push("en".to_string());
    }

    args.extend(antibot::resolve_auth_args(&settings));
    args.extend(resolve_js_runtime_args(&binaries));
    args.push(url.to_string());

    let (code, _, stderr) = crate::process::run_hidden_capture(job_manager, ytdlp, &args).await?;
    if code != 0 {
        return Err(stderr
            .lines()
            .rev()
            .find(|l| l.contains("ERROR:"))
            .unwrap_or("Subtitle extraction failed (check rate limits or availability).")
            .to_string());
    }

    if let Some(found) = find_written_file_by_stem(&out_path.with_extension("")) {
        return Ok(normalize_output_path(&found));
    }

    Ok(normalize_output_path(&dir))
}

fn clean_na(s: &str) -> String {
    let t = s.trim();
    if t.is_empty() || t == "NA" || t == "Unknown" {
        String::new()
    } else {
        t.to_string()
    }
}

fn simplify_status_line(line: &str) -> Option<String> {
    let lower = line.to_lowercase();
    if lower.contains("solving") || lower.contains("nsig") || lower.contains("js challenge") {
        Some("[JS] Solving player challenge...".to_string())
    } else if lower.contains("[merger]") || lower.contains("merging formats") {
        Some("Merging streams with FFmpeg...".to_string())
    } else if lower.contains("[videoconvertor]") || lower.contains("converting") {
        Some("Recoding to compatible H.264/AAC...".to_string())
    } else if lower.contains("[extractaudio]") {
        Some("Extracting audio track with FFmpeg...".to_string())
    } else if lower.contains("[embedthumbnail]") || lower.contains("[embedsubtitle]") {
        Some("Embedding metadata & subtitles...".to_string())
    } else if lower.contains("destination:") {
        Some("Downloading stream...".to_string())
    } else {
        None
    }
}

fn emit_progress(app: &AppHandle, job: &DownloadJobState) {
    let _ = app.emit(
        "download:progress",
        DownloadProgressEvent {
            job_id: job.job_id.clone(),
            status: job.status.clone(),
            progress_pct: job.progress_pct,
            speed: job.speed.clone(),
            eta: job.eta.clone(),
            downloaded_bytes: job.downloaded_bytes,
            total_bytes: job.total_bytes,
            status_line: job.status_line.clone(),
            elapsed_str: job.elapsed_str.clone(),
        },
    );
}

fn normalize_output_path(path: &Path) -> String {
    let raw = std::fs::canonicalize(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .to_string();
    let stripped = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    if cfg!(target_os = "windows") {
        stripped.replace('/', "\\")
    } else {
        stripped.to_string()
    }
}

fn resolve_target_dir(settings: &AppSettings, playlist_title: Option<&str>) -> PathBuf {
    let base = PathBuf::from(&settings.download_dir);
    if let Some(pl) = playlist_title {
        let trimmed = pl.trim();
        if !trimmed.is_empty() {
            let (safe_pl, _) = sanitize_filename(trimmed);
            return base.join(safe_pl);
        }
    }
    base
}

async fn wait_for_file_size(path: &Path) -> u64 {
    let mut delay = 40u64;
    for _ in 0..5 {
        if let Ok(meta) = tokio::fs::metadata(path).await {
            return meta.len();
        }
        tokio::time::sleep(Duration::from_millis(delay)).await;
        delay *= 2;
    }
    0
}

fn find_written_file_by_stem(stem_path: &Path) -> Option<PathBuf> {
    let parent = stem_path.parent()?;
    let stem_name = stem_path.file_name()?.to_string_lossy().to_string();
    let entries = std::fs::read_dir(parent).ok()?;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_file() {
            if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                if name.starts_with(&stem_name)
                    && !name.ends_with(".part")
                    && !name.ends_with(".ytdl")
                {
                    return Some(p);
                }
            }
        }
    }
    None
}

pub fn sanitize_filename(raw: &str) -> (String, bool) {
    const FORBIDDEN: [char; 9] = [':', '*', '?', '"', '<', '>', '|', '/', '\\'];
    let mut changed = false;
    let mut cleaned = String::with_capacity(raw.len());

    for ch in raw.chars() {
        if FORBIDDEN.contains(&ch) || ch.is_control() {
            changed = true;
            cleaned.push('_');
        } else {
            cleaned.push(ch);
        }
    }

    let trimmed = cleaned.trim_matches(|c: char| c == ' ' || c == '.').to_string();
    if trimmed.len() != cleaned.len() {
        changed = true;
    }

    let mut final_name = if trimmed.is_empty() {
        changed = true;
        "video".to_string()
    } else {
        trimmed
    };

    let stem_upper = final_name
        .split('.')
        .next()
        .unwrap_or(&final_name)
        .to_uppercase();
    const RESERVED: [&str; 22] = [
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    if RESERVED.contains(&stem_upper.as_str()) {
        final_name = format!("_{final_name}");
        changed = true;
    }

    (final_name, changed)
}

pub fn build_safe_output_path(dir: &Path, raw_stem: &str, ext: &str) -> PathBuf {
    let dir_len = dir.to_string_lossy().chars().count();
    let ext_len = ext.chars().count() + 1;
    // Keep full path safely under 240 chars leaving room for .part / collision suffixes
    let max_stem_chars = 225usize.saturating_sub(dir_len + ext_len + 1).max(16);

    let truncated_stem: String = raw_stem.chars().take(max_stem_chars).collect();
    let trimmed_stem = truncated_stem
        .trim_end_matches(|c: char| c == ' ' || c == '.')
        .to_string();
    let base_stem = if trimmed_stem.is_empty() {
        "video".to_string()
    } else {
        trimmed_stem
    };

    let candidate = dir.join(format!("{base_stem}.{ext}"));
    if !candidate.exists() {
        return candidate;
    }

    for idx in 1..1000 {
        let next = dir.join(format!("{base_stem} ({idx}).{ext}"));
        if !next.exists() {
            return next;
        }
    }

    dir.join(format!("{base_stem}_{}.{}", Uuid::new_v4(), ext))
}

pub fn tokenize_custom_args(input: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut chars = input.chars().peekable();

    while let Some(c) = chars.next() {
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                } else if c == '\\' && q == '"' {
                    if let Some(&next) = chars.peek() {
                        if next == '"' || next == '\\' {
                            current.push(chars.next().unwrap());
                            continue;
                        }
                    }
                    current.push(c);
                } else {
                    current.push(c);
                }
            }
            None => {
                if c == '"' || c == '\'' {
                    quote = Some(c);
                } else if c.is_whitespace() {
                    if !current.is_empty() {
                        args.push(std::mem::take(&mut current));
                    }
                } else {
                    current.push(c);
                }
            }
        }
    }

    if !current.is_empty() {
        args.push(current);
    }
    args
}

pub(crate) fn sanitize_custom_args(tokens: Vec<String>) -> Vec<String> {
    let mut safe = Vec::with_capacity(tokens.len());
    let mut skip_next = false;
    for tok in tokens {
        if skip_next {
            skip_next = false;
            continue;
        }
        let lower = tok.to_lowercase();
        if lower == "--exec" || lower == "--exec-before-download" {
            skip_next = true;
            continue;
        }
        if lower.starts_with("--exec=") || lower.starts_with("--exec-before-download=") {
            continue;
        }
        safe.push(tok);
    }
    safe
}

pub(crate) fn is_youtube_url(url: &str) -> bool {
    let lower = url.to_lowercase();
    lower.contains("youtube.com/")
        || lower.contains("youtu.be/")
        || lower.contains("youtube-nocookie.com/")
}

pub(crate) fn is_hls_or_dash_url(url: &str) -> bool {
    let lower = url.to_lowercase();
    lower.contains(".m3u8") || lower.contains(".mpd")
}

pub(crate) fn has_any_flag(tokens: &[String], flags: &[&str]) -> bool {
    tokens.iter().any(|tok| {
        flags
            .iter()
            .any(|f| tok == f || tok.starts_with(&format!("{f}=")))
    })
}

fn can_decouple_ffmpeg(req: &DownloadRequest, binaries: &BinaryStatus) -> bool {
    let start_trim = req.clip_start.as_deref().map(str::trim).unwrap_or("");
    let end_trim = req.clip_end.as_deref().map(str::trim).unwrap_or("");
    binaries.ffmpeg.found
        && !req.is_live
        && !req.split_chapters
        && !req.sponsorblock_remove
        && !req.skip_intro
        && start_trim.is_empty()
        && end_trim.is_empty()
}

fn find_raw_sidecar_files(raw_prefix: &str) -> (Vec<PathBuf>, Option<PathBuf>) {
    let prefix_path = Path::new(raw_prefix);
    let Some(parent) = prefix_path.parent() else {
        return (Vec::new(), None);
    };
    let Some(prefix_name) = prefix_path.file_name().and_then(|n| n.to_str()) else {
        return (Vec::new(), None);
    };
    let mut subs = Vec::new();
    let mut thumb = None;
    if let Ok(entries) = std::fs::read_dir(parent) {
        for entry in entries.flatten() {
            let p = entry.path();
            if !p.is_file() {
                continue;
            }
            let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if !name.starts_with(prefix_name) {
                continue;
            }
            let ext = p
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_lowercase();
            match ext.as_str() {
                "vtt" | "srt" | "ass" | "lrc" => subs.push(p),
                "jpg" | "jpeg" | "png" | "webp" => {
                    if thumb.is_none() {
                        thumb = Some(p);
                    }
                }
                _ => {}
            }
        }
    }
    (subs, thumb)
}

fn cleanup_raw_files(raw_prefix: &str) {
    let prefix_path = Path::new(raw_prefix);
    let Some(parent) = prefix_path.parent() else {
        return;
    };
    let Some(prefix_name) = prefix_path.file_name().and_then(|n| n.to_str()) else {
        return;
    };
    if let Ok(entries) = std::fs::read_dir(parent) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file() {
                if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                    if name.starts_with(prefix_name) {
                        let _ = std::fs::remove_file(&p);
                    }
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_ffmpeg_postprocess(
    manager: &DownloadManager,
    app: &AppHandle,
    job_manager: &JobManager,
    binaries: &BinaryStatus,
    hw_encoder: &str,
    job_id: &str,
    req: &DownloadRequest,
    container: &str,
    raw_prefix: &str,
    raw_streams: &[DownloadedStream],
    output_path: &Path,
    cancel: &CancellationToken,
) -> Result<(), String> {
    let ffmpeg = binaries
        .ffmpeg
        .path
        .as_deref()
        .ok_or_else(|| "ffmpeg binary missing".to_string())?;

    let (subs, thumb) = find_raw_sidecar_files(raw_prefix);
    let existing_streams: Vec<DownloadedStream> = raw_streams
        .iter()
        .filter(|s| s.path.exists())
        .cloned()
        .collect();

    if existing_streams.is_empty() {
        cleanup_raw_files(raw_prefix);
        return Err("No downloaded stream files found for FFmpeg post-processing.".to_string());
    }

    let mut args: Vec<String> = vec!["-y".to_string(), "-hide_banner".to_string(), "-loglevel".to_string(), "error".to_string()];

    if req.mode == "audio_only" {
        let audio_in = existing_streams
            .iter()
            .find(|s| s.acodec != "none")
            .unwrap_or(&existing_streams[0]);
        args.push("-i".to_string());
        args.push(audio_in.path.to_string_lossy().to_string());

        let embed_thumb = req.download_thumbnail && thumb.is_some() && matches!(container, "mp3" | "m4a");
        if embed_thumb {
            if let Some(ref t) = thumb {
                args.push("-i".to_string());
                args.push(t.to_string_lossy().to_string());
                args.push("-map".to_string());
                args.push("0:a:0".to_string());
                args.push("-map".to_string());
                args.push("1:v:0".to_string());
                args.push("-c:v".to_string());
                args.push("mjpeg".to_string());
                args.push("-disposition:v:0".to_string());
                args.push("attached_pic".to_string());
            }
        } else {
            args.push("-vn".to_string());
        }

        match container {
            "mp3" => {
                args.extend(["-c:a", "libmp3lame", "-q:a", "0"].into_iter().map(String::from));
            }
            "m4a" => {
                args.extend(["-c:a", "aac", "-b:a", "192k"].into_iter().map(String::from));
            }
            "opus" => {
                args.extend(["-c:a", "libopus", "-b:a", "128k"].into_iter().map(String::from));
            }
            _ => {
                args.extend(["-c:a", "copy"].into_iter().map(String::from));
            }
        }
    } else {
        let video_stream = existing_streams
            .iter()
            .find(|s| s.vcodec != "none")
            .unwrap_or(&existing_streams[0]);
        let audio_streams: Vec<&DownloadedStream> = existing_streams
            .iter()
            .filter(|s| s.acodec != "none" && s.path != video_stream.path)
            .collect();

        let mut input_idx = 0usize;
        args.push("-i".to_string());
        args.push(video_stream.path.to_string_lossy().to_string());
        let v_idx = input_idx;
        input_idx += 1;

        let mut a_indices = Vec::new();
        for a in &audio_streams {
            args.push("-i".to_string());
            args.push(a.path.to_string_lossy().to_string());
            a_indices.push(input_idx);
            input_idx += 1;
        }

        let mut s_indices = Vec::new();
        for s in &subs {
            args.push("-i".to_string());
            args.push(s.to_string_lossy().to_string());
            s_indices.push(input_idx);
            input_idx += 1;
        }

        let embed_thumb = req.download_thumbnail && thumb.is_some() && matches!(container, "mp4" | "mkv");
        let t_idx = if embed_thumb {
            if let Some(ref t) = thumb {
                args.push("-i".to_string());
                args.push(t.to_string_lossy().to_string());
                let idx = input_idx;
                Some(idx)
            } else {
                None
            }
        } else {
            None
        };

        args.push("-map".to_string());
        args.push(format!("{v_idx}:v:0"));

        if a_indices.is_empty() {
            args.push("-map".to_string());
            args.push(format!("{v_idx}:a?"));
        } else {
            for idx in a_indices {
                args.push("-map".to_string());
                args.push(format!("{idx}:a:0"));
            }
        }

        for idx in &s_indices {
            args.push("-map".to_string());
            args.push(format!("{idx}:s"));
        }

        if let Some(idx) = t_idx {
            args.push("-map".to_string());
            args.push(format!("{idx}:v:0"));
        }

        if req.recode_compatible {
            args.extend([
                "-c:v",
                hw_encoder,
                "-c:a",
                "aac",
                "-b:a",
                "192k",
            ].into_iter().map(String::from));
            if container == "mp4" {
                args.extend(["-movflags", "+faststart"].into_iter().map(String::from));
            }
        } else {
            args.push("-c:v".to_string());
            args.push("copy".to_string());

            let detected_acodec = audio_streams
                .first()
                .map(|a| a.acodec.to_lowercase())
                .unwrap_or_else(|| req.audio_codec.to_lowercase());
            let needs_mp4_aac = container == "mp4"
                && !detected_acodec.contains("aac")
                && !detected_acodec.contains("mp4a")
                && !detected_acodec.contains("mp3");
            if needs_mp4_aac {
                args.extend(["-c:a", "aac", "-b:a", "192k"].into_iter().map(String::from));
            } else {
                args.push("-c:a".to_string());
                args.push("copy".to_string());
            }
            if container == "mp4" {
                args.extend(["-movflags", "+faststart"].into_iter().map(String::from));
            }
        }

        if !s_indices.is_empty() {
            args.push("-c:s".to_string());
            args.push(if container == "mp4" { "mov_text" } else { "srt" }.to_string());
        }

        if t_idx.is_some() {
            args.push("-c:v:1".to_string());
            args.push("mjpeg".to_string());
            args.push("-disposition:v:1".to_string());
            args.push("attached_pic".to_string());
        }
    }

    args.push("-metadata".to_string());
    args.push(format!("title={}", req.title));
    if !req.channel.trim().is_empty() {
        args.push("-metadata".to_string());
        args.push(format!("artist={}", req.channel));
    }
    args.push(output_path.to_string_lossy().to_string());

    let mut child = spawn_and_attach(job_manager, ffmpeg, &args)?;
    let status = tokio::select! {
        _ = cancel.cancelled() => {
            let _ = child.kill().await;
            cleanup_raw_files(raw_prefix);
            return Ok(());
        }
        res = child.wait() => res.map_err(|e| format!("FFmpeg execution failed: {e}"))?,
    };

    cleanup_raw_files(raw_prefix);

    if !status.success() {
        if let Some(j) = manager.jobs.write().await.get_mut(job_id) {
            j.logs.push(format!("[FFmpeg] exited with status {:?}", status.code()));
            emit_progress(app, j);
        }
        return Err(format!("FFmpeg post-processing exited with code {}", status.code().unwrap_or(-1)));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inspect::compute_filesize;

    #[test]
    fn test_sanitize_filename_windows_rules() {
        let (name, changed) = sanitize_filename("CON");
        assert_eq!(name, "_CON");
        assert!(changed);

        let (name2, changed2) = sanitize_filename("My: Video? <Test> / 2026.. ");
        assert_eq!(name2, "My_ Video_ _Test_ _ 2026");
        assert!(changed2);

        let (name3, changed3) = sanitize_filename("Clean Title");
        assert_eq!(name3, "Clean Title");
        assert!(!changed3);
    }

    #[test]
    fn test_path_truncation_under_240() {
        let long_dir = PathBuf::from("C:\\Users\\Test\\Downloads\\Vloader");
        let long_stem = "A".repeat(300);
        let result = build_safe_output_path(&long_dir, &long_stem, "mp4");
        assert!(result.to_string_lossy().chars().count() < 240);
    }

    #[test]
    fn test_filesize_fallback_hierarchy() {
        assert_eq!(compute_filesize(Some(5000), Some(4000), Some(1000.0), Some(10)), (Some(5000), false));
        assert_eq!(compute_filesize(None, Some(4000), Some(1000.0), Some(10)), (Some(4000), true));
        assert_eq!(compute_filesize(None, None, Some(800.0), Some(10)), (Some(1_000_000), true));
        assert_eq!(compute_filesize(None, None, None, Some(10)), (None, false));
    }

    #[test]
    fn test_tokenize_custom_args() {
        let tokens = tokenize_custom_args("--limit-rate 10M --sponsorblock-remove \"all,intro\"");
        assert_eq!(
            tokens,
            vec!["--limit-rate", "10M", "--sponsorblock-remove", "all,intro"]
        );
    }

    fn mock_binaries(aria2c_found: bool) -> BinaryStatus {
        use crate::models::BinaryInfo;
        BinaryStatus {
            yt_dlp: BinaryInfo {
                found: true,
                path: Some("yt-dlp.exe".into()),
                source: "bundled".into(),
                error: None,
            },
            ffmpeg: BinaryInfo {
                found: true,
                path: Some("ffmpeg.exe".into()),
                source: "bundled".into(),
                error: None,
            },
            ffprobe: BinaryInfo {
                found: true,
                path: Some("ffprobe.exe".into()),
                source: "bundled".into(),
                error: None,
            },
            aria2c: BinaryInfo {
                found: aria2c_found,
                path: if aria2c_found { Some("aria2c.exe".into()) } else { None },
                source: if aria2c_found { "bundled".into() } else { "missing".into() },
                error: None,
            },
            js_runtime: None,
            js_runtime_path: None,
        }
    }

    fn mock_request(url: &str) -> DownloadRequest {
        DownloadRequest {
            url: url.to_string(),
            title: "Test".into(),
            thumbnail: String::new(),
            channel: "Chan".into(),
            duration_str: "01:00".into(),
            mode: "video_audio".into(),
            format_id: Some("137".into()),
            container: "mp4".into(),
            video_codec: "avc1".into(),
            audio_codec: "aac".into(),
            quality_label: "1080p".into(),
            audio_track_ids: vec![],
            subtitle_mode: "none".into(),
            subtitle_langs: vec![],
            recode_compatible: false,
            download_thumbnail: false,
            download_separate_mp3: false,
            sponsorblock_remove: false,
            skip_intro: false,
            split_chapters: false,
            clip_start: None,
            clip_end: None,
            custom_args: String::new(),
            is_live: false,
            allow_metered: true,
            playlist_title: None,
            is_batch: false,
        }
    }

    #[test]
    fn test_smart_ytdlp_flags_and_custom_override() {
        let settings = AppSettings::default();
        let bins = mock_binaries(true);
        let mut req = mock_request("https://www.youtube.com/watch?v=dQw4w9WgXcQ");

        let args = build_ytdlp_args(&req, &settings, &bins, "libx264", "mp4", "out.%(ext)s", &[], &[], true);
        assert!(args.windows(2).any(|w| w == ["--concurrent-fragments", "6"]));
        assert!(args.windows(2).any(|w| w == ["--http-chunk-size", "10M"]));
        assert!(args.windows(2).any(|w| w == ["--throttled-rate", "150K"]));
        assert!(args.windows(2).any(|w| w == ["--retries", "10"]));
        assert!(args.windows(2).any(|w| w == ["--fragment-retries", "10"]));
        assert!(args.contains(&"--force-ipv4".to_string()));
        assert!(!args.contains(&"--sleep-requests".to_string()));

        // Batch jitter guardrail
        req.is_batch = true;
        let batch_args = build_ytdlp_args(&req, &settings, &bins, "libx264", "mp4", "out.%(ext)s", &[], &[], true);
        assert!(batch_args.windows(2).any(|w| w == ["--sleep-requests", "1"]));
        assert!(batch_args.windows(2).any(|w| w == ["--min-sleep-interval", "2"]));
        assert!(batch_args.windows(2).any(|w| w == ["--max-sleep-interval", "5"]));

        // Custom user CLI arguments take precedence over default speed flags
        req.custom_args = "--concurrent-fragments 2 --http-chunk-size 2M --force-ipv6".to_string();
        let override_args = build_ytdlp_args(&req, &settings, &bins, "libx264", "mp4", "out.%(ext)s", &[], &[], true);
        assert!(!override_args.windows(2).any(|w| w == ["--concurrent-fragments", "6"]));
        assert!(override_args.windows(2).any(|w| w == ["--concurrent-fragments", "2"]));
        assert!(!override_args.windows(2).any(|w| w == ["--http-chunk-size", "10M"]));
        assert!(override_args.windows(2).any(|w| w == ["--http-chunk-size", "2M"]));
        assert!(!override_args.contains(&"--force-ipv4".to_string()));
        assert!(override_args.contains(&"--force-ipv6".to_string()));
    }

    #[test]
    fn test_aria2c_and_domain_helpers() {
        let mut settings = AppSettings::default();
        settings.use_aria2c = true;
        let bins = mock_binaries(true);

        let req_http = mock_request("https://www.youtube.com/watch?v=abc");
        let args_http = build_ytdlp_args(&req_http, &settings, &bins, "libx264", "mp4", "out.%(ext)s", &[], &[], true);
        assert!(args_http.windows(2).any(|w| w == ["--downloader", "aria2c"]));

        let req_hls = mock_request("https://example.com/stream.m3u8");
        let args_hls = build_ytdlp_args(&req_hls, &settings, &bins, "libx264", "mp4", "out.%(ext)s", &[], &[], true);
        assert!(!args_hls.contains(&"aria2c".to_string()));

        assert!(is_youtube_url("https://youtu.be/xyz"));
        assert!(is_youtube_url("https://music.youtube.com/watch?v=xyz"));
        assert!(!is_youtube_url("https://vimeo.com/12345"));
    }

    #[test]
    fn test_sanitize_custom_args_blocks_exec() {
        let tokens = tokenize_custom_args("--limit-rate 5M --exec \"calc.exe\" --exec-before-download=whoami --retries 3");
        let safe = sanitize_custom_args(tokens);
        assert_eq!(safe, vec!["--limit-rate", "5M", "--retries", "3"]);
    }
}
