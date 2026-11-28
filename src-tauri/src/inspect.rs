use crate::antibot;
use crate::models::{
    AppSettings, AudioTrack, BinaryStatus, InspectResponse, MediaFormat, PlaylistEntry,
    PlaylistInfo, SingleVideoInfo, SubtitleTrack,
};
use crate::process::{run_hidden_capture, JobManager};
use crate::search::format_duration;
use serde_json::Value;
use std::collections::HashSet;

pub fn resolve_cookie_args(cookie_browser: &str) -> Vec<String> {
    antibot::resolve_cookie_args(cookie_browser)
}

pub fn resolve_js_runtime_args(binaries: &BinaryStatus) -> Vec<String> {
    if let (Some(rt), Some(path)) = (&binaries.js_runtime, &binaries.js_runtime_path) {
        vec!["--js-runtimes".to_string(), format!("{rt}:{path}")]
    } else if let Some(rt) = &binaries.js_runtime {
        vec!["--js-runtimes".to_string(), rt.clone()]
    } else {
        Vec::new()
    }
}

fn normalize_inspect_url(raw: &str) -> String {
    let t = raw.trim();
    let lower = t.to_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        t.to_string()
    } else {
        format!("https://{t}")
    }
}

fn is_playlist_or_tab_url(url: &str) -> bool {
    let lower = url.to_lowercase();
    lower.contains("list=")
        || lower.contains("/playlist")
        || lower.contains("/channel/")
        || lower.contains("/@")
        || lower.contains("/videos")
        || lower.contains("/streams")
}

async fn run_inspect_attempt(
    job_manager: &JobManager,
    ytdlp: &str,
    binaries: &BinaryStatus,
    normalized_url: &str,
    auth_args: &[String],
    extra_args: &[String],
) -> Result<(i32, String, String), String> {
    let mut args = vec![
        "--dump-single-json".to_string(),
        "--no-warnings".to_string(),
    ];
    if antibot::prefer_ipv4() && !extra_args.iter().any(|a| a == "--force-ipv4") {
        args.push("--force-ipv4".to_string());
    }
    if is_playlist_or_tab_url(normalized_url) {
        args.push("--flat-playlist".to_string());
    } else {
        args.push("--no-playlist".to_string());
    }
    args.extend(auth_args.iter().cloned());
    args.extend(extra_args.iter().cloned());
    args.extend(resolve_js_runtime_args(binaries));
    args.push(normalized_url.to_string());

    run_hidden_capture(job_manager, ytdlp, &args).await
}

pub async fn inspect_media(
    job_manager: &JobManager,
    binaries: &BinaryStatus,
    settings: &AppSettings,
    url: &str,
) -> Result<InspectResponse, String> {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return Err("Please enter a valid URL.".to_string());
    }
    let normalized_url = normalize_inspect_url(trimmed);

    let ytdlp = binaries.yt_dlp.path.as_deref().ok_or_else(|| {
        "yt-dlp binary is missing. Place yt-dlp.exe in resources/bin or install it in PATH."
            .to_string()
    })?;

    let base_auth = antibot::resolve_auth_args(settings);
    let (mut code, mut stdout, mut stderr) =
        run_inspect_attempt(job_manager, ytdlp, binaries, &normalized_url, &base_auth, &[]).await?;

    let needs_cascade = (code != 0 || stdout.trim().is_empty())
        && (antibot::is_bot_challenge_error(&stderr) || antibot::is_cookie_db_error(&stderr));

    if needs_cascade {
        let mut tried_stages: Vec<String> = Vec::new();
        let mut saw_cookie_lock = antibot::is_cookie_db_error(&stderr);
        let mut bot_stderr = if antibot::is_bot_challenge_error(&stderr) {
            stderr.clone()
        } else {
            String::new()
        };
        let mut unlocked = false;

        // If configured browser cookies themselves failed, drop them so Stage 1 can run cleanly
        let stage1_auth = if antibot::is_cookie_db_error(&stderr) {
            Vec::new()
        } else {
            base_auth.clone()
        };

        // Stage 1 (Most Automated): IPv4 route & alternate YouTube player clients
        for (label, client_args) in antibot::client_fallback_variants() {
            tried_stages.push(label.to_string());
            let res = run_inspect_attempt(
                job_manager,
                ytdlp,
                binaries,
                &normalized_url,
                &stage1_auth,
                &client_args,
            )
            .await?;
            if res.0 == 0 && !res.1.trim().is_empty() {
                if client_args.iter().any(|a| a == "--force-ipv4") {
                    antibot::set_prefer_ipv4(true);
                }
                code = res.0;
                stdout = res.1;
                stderr = res.2;
                unlocked = true;
                break;
            }
            if antibot::is_cookie_db_error(&res.2) {
                saw_cookie_lock = true;
            } else if antibot::is_bot_challenge_error(&res.2) {
                bot_stderr = res.2.clone();
            }
            stderr = res.2;
        }

        // Stage 2 (Automated): Auto-probe verified local browser cookie stores (with IPv4)
        if !unlocked && settings.cookies_file.trim().is_empty() {
            let ipv4_flag = vec!["--force-ipv4".to_string()];
            for (browser_label, browser_auth) in
                antibot::detect_available_browser_cookies(&settings.cookie_browser)
            {
                tried_stages.push(browser_label);
                let res = run_inspect_attempt(
                    job_manager,
                    ytdlp,
                    binaries,
                    &normalized_url,
                    &browser_auth,
                    &ipv4_flag,
                )
                .await?;
                if res.0 == 0 && !res.1.trim().is_empty() {
                    antibot::set_prefer_ipv4(true);
                    code = res.0;
                    stdout = res.1;
                    stderr = res.2;
                    unlocked = true;
                    break;
                }
                if antibot::is_cookie_db_error(&res.2) {
                    saw_cookie_lock = true;
                } else if antibot::is_bot_challenge_error(&res.2) {
                    bot_stderr = res.2.clone();
                }
            }
        }

        if !unlocked && (!bot_stderr.is_empty() || antibot::is_bot_challenge_error(&stderr)) {
            return Err(antibot::format_bot_gate_error(&tried_stages, saw_cookie_lock));
        }
    }

    if code != 0 || stdout.trim().is_empty() {
        return Err(classify_inspect_error(&stderr));
    }

    let root: Value = serde_json::from_str(&stdout)
        .map_err(|e| format!("Could not parse media metadata: {e}"))?;

    let is_playlist = root
        .get("_type")
        .and_then(|v| v.as_str())
        .map(|t| t == "playlist" || t == "multi_video")
        .unwrap_or(false)
        || (root.get("entries").and_then(|e| e.as_array()).is_some()
            && root.get("formats").is_none());

    if is_playlist {
        Ok(InspectResponse::Playlist(parse_playlist(&normalized_url, &root)))
    } else {
        let info = parse_single_video(&normalized_url, &root)?;
        if info.formats.is_empty() && !info.is_live {
            return Err("This URL contains no video".to_string());
        }
        Ok(InspectResponse::SingleVideo(info))
    }
}

fn classify_inspect_error(stderr: &str) -> String {
    let lower = stderr.to_lowercase();
    if lower.contains("drm")
        || lower.contains("protected")
        || lower.contains("private video")
        || lower.contains("members-only")
        || lower.contains("sign in to confirm your age")
        || lower.contains("sign in to confirm you're not a bot")
    {
        return "Can't download with this app (DRM/Private)".to_string();
    }
    if lower.contains("unsupported url")
        || lower.contains("no video formats")
        || lower.contains("video unavailable")
        || lower.contains("http error 404")
        || lower.contains("is not a valid url")
    {
        return "This URL contains no video".to_string();
    }

    let first_line = stderr
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("Unable to inspect media URL.");
    first_line.trim().to_string()
}

fn parse_playlist(input_url: &str, root: &Value) -> PlaylistInfo {
    let id = root
        .get("id")
        .and_then(|v| v.as_str())
        .unwrap_or("playlist")
        .to_string();
    let title = root
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or("Untitled Playlist")
        .to_string();
    let channel = root
        .get("channel")
        .or_else(|| root.get("uploader"))
        .and_then(|v| v.as_str())
        .unwrap_or("Playlist")
        .to_string();

    let raw_entries = root
        .get("entries")
        .and_then(|e| e.as_array())
        .cloned()
        .unwrap_or_default();

    let mut entries = Vec::new();
    for (idx, item) in raw_entries.iter().enumerate() {
        let eid = item
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let etitle = item
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or("Untitled Video")
            .to_string();
        if etitle == "[Deleted video]" || etitle == "[Private video]" {
            continue;
        }
        let duration_sec = item
            .get("duration")
            .and_then(|v| v.as_f64())
            .map(|d| d as u64);
        let is_live = item
            .get("live_status")
            .and_then(|v| v.as_str())
            .map(|s| s == "is_live" || s == "is_upcoming")
            .unwrap_or(false)
            || item.get("is_live").and_then(|v| v.as_bool()).unwrap_or(false);

        let eurl = item
            .get("url")
            .or_else(|| item.get("webpage_url"))
            .and_then(|v| v.as_str())
            .map(|u| {
                if u.starts_with("http") {
                    u.to_string()
                } else if !eid.is_empty() {
                    format!("https://www.youtube.com/watch?v={eid}")
                } else {
                    input_url.to_string()
                }
            })
            .unwrap_or_else(|| {
                if !eid.is_empty() {
                    format!("https://www.youtube.com/watch?v={eid}")
                } else {
                    input_url.to_string()
                }
            });

        let thumb = item
            .get("thumbnails")
            .and_then(|v| v.as_array())
            .and_then(|a| a.last())
            .and_then(|t| t.get("url"))
            .and_then(|u| u.as_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| {
                if !eid.is_empty() {
                    format!("https://i.ytimg.com/vi/{eid}/hqdefault.jpg")
                } else {
                    String::new()
                }
            });

        let echannel = item
            .get("channel")
            .or_else(|| item.get("uploader"))
            .and_then(|v| v.as_str())
            .unwrap_or(&channel)
            .to_string();

        entries.push(PlaylistEntry {
            index: idx + 1,
            id: eid,
            url: eurl,
            title: etitle,
            thumbnail: thumb,
            channel: echannel,
            duration_sec,
            duration_str: if is_live {
                "LIVE".to_string()
            } else {
                duration_sec.map(format_duration).unwrap_or_default()
            },
            is_live,
        });
    }

    let thumbnail = root
        .get("thumbnails")
        .and_then(|v| v.as_array())
        .and_then(|a| a.last())
        .and_then(|t| t.get("url"))
        .and_then(|u| u.as_str())
        .map(|s| s.to_string())
        .or_else(|| entries.first().map(|e| e.thumbnail.clone()))
        .unwrap_or_default();

    let entry_count = entries.len();
    PlaylistInfo {
        id,
        url: input_url.to_string(),
        title,
        thumbnail,
        channel,
        entry_count,
        entries,
    }
}

fn parse_single_video(input_url: &str, root: &Value) -> Result<SingleVideoInfo, String> {
    let id = root
        .get("id")
        .and_then(|v| v.as_str())
        .unwrap_or("video")
        .to_string();
    let url = root
        .get("webpage_url")
        .and_then(|v| v.as_str())
        .unwrap_or(input_url)
        .to_string();
    let title = root
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or("Untitled Video")
        .to_string();
    let thumbnail = root
        .get("thumbnail")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .or_else(|| {
            root.get("thumbnails")
                .and_then(|v| v.as_array())
                .and_then(|a| a.last())
                .and_then(|t| t.get("url"))
                .and_then(|u| u.as_str())
                .map(|s| s.to_string())
        })
        .unwrap_or_default();
    let channel = root
        .get("channel")
        .or_else(|| root.get("uploader"))
        .and_then(|v| v.as_str())
        .unwrap_or("Unknown")
        .to_string();

    let duration_sec = root
        .get("duration")
        .and_then(|v| v.as_f64())
        .map(|d| d as u64);

    let live_status = root
        .get("live_status")
        .and_then(|v| v.as_str())
        .unwrap_or("not_live")
        .to_string();
    let is_live = root.get("is_live").and_then(|v| v.as_bool()).unwrap_or(false)
        || live_status == "is_live"
        || live_status == "is_upcoming";

    let duration_str = if is_live {
        "LIVE".to_string()
    } else {
        duration_sec.map(format_duration).unwrap_or_default()
    };

    let raw_formats = root
        .get("formats")
        .and_then(|f| f.as_array())
        .cloned()
        .unwrap_or_default();

    let mut formats = Vec::new();
    let mut audio_tracks = Vec::new();
    let mut seen_audio_ids = HashSet::new();

    for f in &raw_formats {
        let format_id = f
            .get("format_id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if format_id.is_empty() {
            continue;
        }
        let ext = f
            .get("ext")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if ext == "mhtml" {
            continue;
        }

        let vcodec = f
            .get("vcodec")
            .and_then(|v| v.as_str())
            .unwrap_or("none")
            .to_string();
        let acodec = f
            .get("acodec")
            .and_then(|v| v.as_str())
            .unwrap_or("none")
            .to_string();

        let has_video = vcodec != "none" && !vcodec.is_empty();
        let has_audio = acodec != "none" && !acodec.is_empty();
        if !has_video && !has_audio {
            continue;
        }

        let width = f.get("width").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
        let height = f.get("height").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
        let fps = f.get("fps").and_then(|v| v.as_f64());
        let tbr = f.get("tbr").and_then(|v| v.as_f64());
        let abr = f.get("abr").and_then(|v| v.as_f64());

        let exact_size = f.get("filesize").and_then(|v| v.as_u64());
        let approx_size = f.get("filesize_approx").and_then(|v| v.as_u64());
        let (filesize, is_estimated) = compute_filesize(exact_size, approx_size, tbr, duration_sec);

        let resolution = if has_video {
            if width > 0 && height > 0 {
                format!("{}p", width.min(height))
            } else if height > 0 {
                format!("{height}p")
            } else {
                f.get("resolution")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Video")
                    .to_string()
            }
        } else {
            "Audio".to_string()
        };

        let format_note = f
            .get("format_note")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();

        let compat_score = compute_compat_score(&vcodec, &acodec);

        if has_audio && !has_video && seen_audio_ids.insert(format_id.clone()) {
            let lang = f
                .get("language")
                .and_then(|v| v.as_str())
                .unwrap_or("und")
                .to_string();
            let lang_pref = f
                .get("language_preference")
                .and_then(|v| v.as_i64())
                .unwrap_or(0);
            let note_lower = format_note.to_lowercase();
            let is_original = note_lower.contains("original")
                || note_lower.contains("default")
                || lang_pref > 0;
            let label = if !format_note.is_empty() && lang != "und" {
                format!("{lang} — {format_note}")
            } else if lang != "und" {
                lang.clone()
            } else if !format_note.is_empty() {
                format_note.clone()
            } else {
                format!("Default Audio ({ext})")
            };
            audio_tracks.push(AudioTrack {
                format_id: format_id.clone(),
                lang,
                label,
                ext: ext.clone(),
                acodec: simplify_codec(&acodec),
                abr: abr.or(tbr),
                filesize,
                is_original,
                lang_pref,
            });
        }

        formats.push(MediaFormat {
            format_id,
            ext,
            resolution,
            width,
            height,
            fps,
            vcodec: simplify_codec(&vcodec),
            acodec: simplify_codec(&acodec),
            has_video,
            has_audio,
            filesize,
            is_estimated,
            tbr,
            format_note,
            compat_score,
        });
    }

    // Sort: Highest Resolution -> Smallest Size -> Most Compatible Codec (H.264/AAC > VP9 > AV1)
    formats.sort_by(|a, b| {
        b.height
            .cmp(&a.height)
            .then_with(|| b.width.cmp(&a.width))
            .then_with(|| {
                a.filesize
                    .unwrap_or(u64::MAX)
                    .cmp(&b.filesize.unwrap_or(u64::MAX))
            })
            .then_with(|| b.compat_score.cmp(&a.compat_score))
    });

    audio_tracks.sort_by(|a, b| {
        let a_aac = a.acodec.eq_ignore_ascii_case("aac") || a.ext.eq_ignore_ascii_case("m4a");
        let b_aac = b.acodec.eq_ignore_ascii_case("aac") || b.ext.eq_ignore_ascii_case("m4a");
        b.is_original
            .cmp(&a.is_original)
            .then_with(|| b.lang_pref.cmp(&a.lang_pref))
            .then_with(|| b_aac.cmp(&a_aac))
            .then_with(|| {
                b.abr
                    .unwrap_or(0.0)
                    .partial_cmp(&a.abr.unwrap_or(0.0))
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
    });

    if !audio_tracks.is_empty() && !audio_tracks.iter().any(|t| t.is_original) {
        audio_tracks[0].is_original = true;
    }

    let subtitles = parse_subtitles(root);

    Ok(SingleVideoInfo {
        id,
        url,
        title,
        thumbnail,
        channel,
        duration_sec,
        duration_str,
        is_live,
        live_status,
        formats,
        audio_tracks,
        subtitles,
    })
}

pub fn compute_filesize(
    filesize: Option<u64>,
    filesize_approx: Option<u64>,
    tbr_kbps: Option<f64>,
    duration_sec: Option<u64>,
) -> (Option<u64>, bool) {
    if let Some(exact) = filesize.filter(|&s| s > 0) {
        return (Some(exact), false);
    }
    if let Some(approx) = filesize_approx.filter(|&s| s > 0) {
        return (Some(approx), true);
    }
    if let (Some(tbr), Some(dur)) = (tbr_kbps, duration_sec) {
        if tbr > 0.0 && dur > 0 {
            let est = ((tbr * 1000.0 / 8.0) * dur as f64) as u64;
            if est > 0 {
                return (Some(est), true);
            }
        }
    }
    (None, false)
}

fn compute_compat_score(vcodec: &str, acodec: &str) -> u8 {
    let v = vcodec.to_lowercase();
    let a = acodec.to_lowercase();
    let v_score = if v.contains("avc") || v.contains("h264") {
        30
    } else if v.contains("vp9") || v.contains("vp09") {
        20
    } else if v.contains("av01") || v.contains("av1") {
        10
    } else if v == "none" {
        0
    } else {
        5
    };
    let a_score = if a.contains("mp4a") || a.contains("aac") {
        3
    } else if a.contains("opus") {
        2
    } else {
        1
    };
    v_score + a_score
}

fn simplify_codec(codec: &str) -> String {
    let lower = codec.to_lowercase();
    if lower == "none" || lower.is_empty() {
        "none".to_string()
    } else if lower.starts_with("avc1") || lower.contains("h264") {
        "H.264".to_string()
    } else if lower.starts_with("vp9") || lower.starts_with("vp09") {
        "VP9".to_string()
    } else if lower.starts_with("av01") || lower.contains("av1") {
        "AV1".to_string()
    } else if lower.starts_with("hev1") || lower.starts_with("hvc1") || lower.contains("hevc") {
        "HEVC".to_string()
    } else if lower.starts_with("mp4a") || lower.contains("aac") {
        "AAC".to_string()
    } else if lower.contains("opus") {
        "Opus".to_string()
    } else if lower.contains("mp3") {
        "MP3".to_string()
    } else {
        codec.split('.').next().unwrap_or(codec).to_uppercase()
    }
}

fn parse_subtitles(root: &Value) -> Vec<SubtitleTrack> {
    let mut tracks = Vec::new();
    let mut seen = HashSet::new();

    if let Some(subs) = root.get("subtitles").and_then(|v| v.as_object()) {
        for (lang, entries) in subs {
            if lang == "live_chat" {
                continue;
            }
            if seen.insert(lang.clone()) {
                let name = entries
                    .as_array()
                    .and_then(|a| a.first())
                    .and_then(|e| e.get("name"))
                    .and_then(|n| n.as_str())
                    .unwrap_or(lang)
                    .to_string();
                tracks.push(SubtitleTrack {
                    lang: lang.clone(),
                    name,
                    is_auto: false,
                });
            }
        }
    }

    if let Some(auto_subs) = root.get("automatic_captions").and_then(|v| v.as_object()) {
        for (lang, entries) in auto_subs {
            if lang == "live_chat" || seen.contains(lang) {
                continue;
            }
            if matches!(lang.as_str(), "en" | "en-US" | "en-GB" | "es" | "fr" | "de" | "ja" | "ko" | "zh-Hans" | "ar" | "hi" | "pt" | "ru") {
                seen.insert(lang.clone());
                let name = entries
                    .as_array()
                    .and_then(|a| a.first())
                    .and_then(|e| e.get("name"))
                    .and_then(|n| n.as_str())
                    .map(|n| format!("{n} (Auto)"))
                    .unwrap_or_else(|| format!("{lang} (Auto)"));
                tracks.push(SubtitleTrack {
                    lang: lang.clone(),
                    name,
                    is_auto: true,
                });
            }
        }
    }

    tracks.sort_by(|a, b| a.is_auto.cmp(&b.is_auto).then_with(|| a.name.cmp(&b.name)));
    tracks
}
