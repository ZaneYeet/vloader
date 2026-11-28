use crate::models::{BinaryStatus, SearchPage, SearchResult};
use crate::process::{run_hidden_capture, JobManager};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::OnceLock;
use std::time::Duration;

const INNERTUBE_URL: &str = "https://www.youtube.com/youtubei/v1/search?prettyPrint=false";

static HTTP_CLIENT: OnceLock<reqwest::Client> = OnceLock::new();

fn innertube_client() -> Result<&'static reqwest::Client, String> {
    if let Some(c) = HTTP_CLIENT.get() {
        return Ok(c);
    }
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(7))
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36")
        .build()
        .map_err(|e| e.to_string())?;
    let _ = HTTP_CLIENT.set(client);
    Ok(HTTP_CLIENT.get().expect("HTTP_CLIENT initialized"))
}

pub async fn search_youtube(
    job_manager: &JobManager,
    binaries: &BinaryStatus,
    query: &str,
) -> Result<Vec<SearchResult>, String> {
    let page = search_youtube_page(job_manager, binaries, query, None, 0).await?;
    Ok(page.results)
}

pub async fn search_youtube_page(
    job_manager: &JobManager,
    binaries: &BinaryStatus,
    query: &str,
    continuation: Option<&str>,
    offset: usize,
) -> Result<SearchPage, String> {
    let trimmed = query.trim();
    if trimmed.is_empty() && continuation.is_none() {
        return Ok(SearchPage {
            results: Vec::new(),
            continuation: None,
            has_more: false,
        });
    }

    if let Ok(page) = search_innertube(trimmed, continuation).await {
        if !page.results.is_empty() || continuation.is_some() {
            return Ok(page);
        }
    }

    search_ytdlp_fallback(job_manager, binaries, trimmed, offset).await
}

async fn search_innertube(
    query: &str,
    continuation: Option<&str>,
) -> Result<SearchPage, String> {
    let client = innertube_client()?;

    let context = json!({
        "client": {
            "clientName": "WEB",
            "clientVersion": "2.20241120.01.00",
            "hl": "en",
            "gl": "US"
        }
    });

    let payload = if let Some(token) = continuation.filter(|t| !t.trim().is_empty()) {
        json!({
            "context": context,
            "continuation": token
        })
    } else {
        json!({
            "context": context,
            "query": query
        })
    };

    let resp = client
        .post(INNERTUBE_URL)
        .header("Content-Type", "application/json")
        .json(&payload)
        .send()
        .await
        .map_err(|e| format!("Innertube request failed: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!("Innertube HTTP {}", resp.status()));
    }

    let body: Value = resp
        .json()
        .await
        .map_err(|e| format!("Innertube JSON parse failed: {e}"))?;

    let mut results = Vec::new();
    let mut seen_ids = HashSet::new();
    let mut next_token: Option<String> = None;
    collect_video_renderers_and_token(&body, &mut seen_ids, &mut results, &mut next_token);
    let has_more = next_token.is_some();
    Ok(SearchPage {
        results,
        continuation: next_token,
        has_more,
    })
}

fn collect_video_renderers_and_token(
    val: &Value,
    seen: &mut HashSet<String>,
    out: &mut Vec<SearchResult>,
    next_token: &mut Option<String>,
) {
    match val {
        Value::Object(map) => {
            let regular_count = out.iter().filter(|r| !r.is_short).count();
            if regular_count < 24 {
                if let Some(vr) = map.get("videoRenderer") {
                    if let Some(item) = parse_video_renderer(vr) {
                        if seen.insert(item.id.clone()) {
                            out.push(item);
                        }
                    }
                }
            }
            let short_count = out.iter().filter(|r| r.is_short).count();
            if short_count < 20 {
                if let Some(ri) = map.get("reelItemRenderer") {
                    if let Some(item) = parse_reel_item_renderer(ri) {
                        if seen.insert(item.id.clone()) {
                            out.push(item);
                        }
                    }
                }
                if let Some(sl) = map.get("shortsLockupViewModel") {
                    if let Some(item) = parse_shorts_lockup(sl) {
                        if seen.insert(item.id.clone()) {
                            out.push(item);
                        }
                    }
                }
            }
            if next_token.is_none() {
                if let Some(cir) = map.get("continuationItemRenderer") {
                    if let Some(tok) = cir
                        .pointer("/continuationEndpoint/continuationCommand/token")
                        .and_then(|v| v.as_str())
                    {
                        if !tok.is_empty() {
                            *next_token = Some(tok.to_string());
                        }
                    }
                }
            }
            for v in map.values() {
                collect_video_renderers_and_token(v, seen, out, next_token);
            }
        }
        Value::Array(arr) => {
            for v in arr {
                collect_video_renderers_and_token(v, seen, out, next_token);
            }
        }
        _ => {}
    }
}

fn parse_reel_item_renderer(ri: &Value) -> Option<SearchResult> {
    let id = ri
        .get("videoId")
        .and_then(|v| v.as_str())
        .or_else(|| {
            ri.pointer("/navigationEndpoint/reelWatchEndpoint/videoId")
                .and_then(|v| v.as_str())
        })?
        .to_string();
    let title = ri
        .get("headline")
        .and_then(extract_text)
        .or_else(|| ri.get("title").and_then(extract_text))
        .unwrap_or_else(|| "YouTube Short".to_string());

    let thumbnail = ri
        .pointer("/thumbnail/thumbnails")
        .and_then(|v| v.as_array())
        .and_then(|arr| arr.last())
        .and_then(|t| t.get("url"))
        .and_then(|u| u.as_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg"));

    let view_count = ri
        .get("viewCountText")
        .and_then(extract_text)
        .unwrap_or_default();

    Some(SearchResult {
        url: format!("https://www.youtube.com/shorts/{id}"),
        id,
        title,
        thumbnail,
        duration_str: "SHORT".to_string(),
        duration_sec: Some(60),
        channel: "YouTube Shorts".to_string(),
        view_count,
        is_live: false,
        is_short: true,
    })
}

fn parse_shorts_lockup(sl: &Value) -> Option<SearchResult> {
    let id = sl
        .pointer("/onTap/innertubeCommand/reelWatchEndpoint/videoId")
        .and_then(|v| v.as_str())
        .or_else(|| {
            sl.get("entityId")
                .and_then(|v| v.as_str())
                .and_then(|e| e.strip_prefix("shorts-shelf-item-"))
        })?
        .to_string();
    if id.is_empty() {
        return None;
    }

    let title = sl
        .pointer("/overlayMetadata/primaryText/content")
        .and_then(|v| v.as_str())
        .or_else(|| sl.pointer("/accessibilityText").and_then(|v| v.as_str()))
        .unwrap_or("YouTube Short")
        .to_string();

    let view_count = sl
        .pointer("/overlayMetadata/secondaryText/content")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    let thumbnail = sl
        .pointer("/thumbnailViewModel/thumbnailViewModel/image/sources")
        .or_else(|| sl.pointer("/thumbnail/sources"))
        .and_then(|v| v.as_array())
        .and_then(|arr| arr.last())
        .and_then(|t| t.get("url"))
        .and_then(|u| u.as_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg"));

    Some(SearchResult {
        url: format!("https://www.youtube.com/shorts/{id}"),
        id,
        title,
        thumbnail,
        duration_str: "SHORT".to_string(),
        duration_sec: Some(60),
        channel: "YouTube Shorts".to_string(),
        view_count,
        is_live: false,
        is_short: true,
    })
}

fn parse_video_renderer(vr: &Value) -> Option<SearchResult> {
    let id = vr.get("videoId")?.as_str()?.to_string();
    let title = extract_text(vr.get("title")?)?;

    let thumbnail = vr
        .pointer("/thumbnail/thumbnails")
        .and_then(|v| v.as_array())
        .and_then(|arr| arr.last())
        .and_then(|t| t.get("url"))
        .and_then(|u| u.as_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg"));

    let channel = vr
        .get("ownerText")
        .and_then(extract_text)
        .or_else(|| vr.get("longBylineText").and_then(extract_text))
        .unwrap_or_else(|| "YouTube".to_string());

    let view_count = vr
        .get("shortViewCountText")
        .and_then(extract_text)
        .or_else(|| vr.get("viewCountText").and_then(extract_text))
        .unwrap_or_default();

    let duration_str = vr
        .get("lengthText")
        .and_then(extract_text)
        .unwrap_or_default();

    let mut is_live = false;
    if let Some(badges) = vr.get("badges").and_then(|b| b.as_array()) {
        for badge in badges {
            let label = badge
                .pointer("/metadataBadgeRenderer/style")
                .and_then(|s| s.as_str())
                .unwrap_or("");
            let text = badge
                .pointer("/metadataBadgeRenderer/label")
                .and_then(|s| s.as_str())
                .unwrap_or("");
            if label.contains("LIVE") || text.eq_ignore_ascii_case("LIVE") {
                is_live = true;
            }
        }
    }
    if !is_live && duration_str.is_empty() {
        if let Some(overlays) = vr.get("thumbnailOverlays").and_then(|o| o.as_array()) {
            for ov in overlays {
                let style = ov
                    .pointer("/thumbnailOverlayTimeStatusRenderer/style")
                    .and_then(|s| s.as_str())
                    .unwrap_or("");
                if style == "LIVE" {
                    is_live = true;
                }
            }
        }
    }

    let duration_sec = parse_duration_str(&duration_str);
    let nav_url = vr
        .pointer("/navigationEndpoint/commandMetadata/webCommandMetadata/url")
        .and_then(|s| s.as_str())
        .unwrap_or("");
    let is_short = nav_url.contains("/shorts/");

    let url = if is_short {
        format!("https://www.youtube.com/shorts/{id}")
    } else {
        format!("https://www.youtube.com/watch?v={id}")
    };

    Some(SearchResult {
        id,
        title,
        url,
        thumbnail,
        duration_str: if is_live {
            "LIVE".to_string()
        } else {
            duration_str
        },
        duration_sec,
        channel,
        view_count,
        is_live,
        is_short,
    })
}

fn extract_text(val: &Value) -> Option<String> {
    if let Some(s) = val.get("simpleText").and_then(|v| v.as_str()) {
        return Some(s.to_string());
    }
    if let Some(runs) = val.get("runs").and_then(|v| v.as_array()) {
        let mut combined = String::new();
        for run in runs {
            if let Some(t) = run.get("text").and_then(|v| v.as_str()) {
                combined.push_str(t);
            }
        }
        if !combined.is_empty() {
            return Some(combined);
        }
    }
    None
}

fn parse_duration_str(s: &str) -> Option<u64> {
    let parts: Vec<u64> = s
        .trim()
        .split(':')
        .filter_map(|p| p.trim().parse::<u64>().ok())
        .collect();
    match parts.len() {
        1 => Some(parts[0]),
        2 => Some(parts[0] * 60 + parts[1]),
        3 => Some(parts[0] * 3600 + parts[1] * 60 + parts[2]),
        _ => None,
    }
}

async fn search_ytdlp_fallback(
    job_manager: &JobManager,
    binaries: &BinaryStatus,
    query: &str,
    offset: usize,
) -> Result<SearchPage, String> {
    let ytdlp = binaries
        .yt_dlp
        .path
        .as_deref()
        .ok_or_else(|| "yt-dlp binary not found. Place yt-dlp.exe in resources/bin or add to PATH.".to_string())?;

    let end = offset + 15;
    let start = offset + 1;
    let search_target = format!("ytsearch{end}:{query}");
    let mut args = vec![
        "--flat-playlist".to_string(),
        "--dump-single-json".to_string(),
        "--no-warnings".to_string(),
        "--playlist-start".to_string(),
        start.to_string(),
        "--playlist-end".to_string(),
        end.to_string(),
    ];
    if let (Some(rt), Some(rt_path)) = (&binaries.js_runtime, &binaries.js_runtime_path) {
        args.push("--js-runtimes".to_string());
        args.push(format!("{rt}:{rt_path}"));
    }
    args.push(search_target);

    let (code, stdout, stderr) = run_hidden_capture(job_manager, ytdlp, &args).await?;
    if code != 0 && stdout.trim().is_empty() {
        return Err(format!("Search failed: {}", stderr.trim()));
    }

    let root: Value =
        serde_json::from_str(&stdout).map_err(|e| format!("Failed to parse search JSON: {e}"))?;
    let entries = root
        .get("entries")
        .and_then(|e| e.as_array())
        .cloned()
        .unwrap_or_default();

    let mut out = Vec::new();
    for entry in entries {
        let id = entry
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let title = entry
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or("Untitled")
            .to_string();
        if id.is_empty() {
            continue;
        }
        let duration_sec = entry.get("duration").and_then(|v| v.as_f64()).map(|d| d as u64);
        let is_live = entry
            .get("live_status")
            .and_then(|v| v.as_str())
            .map(|s| s == "is_live")
            .unwrap_or(false)
            || entry.get("is_live").and_then(|v| v.as_bool()).unwrap_or(false);

        let thumbnail = entry
            .get("thumbnails")
            .and_then(|v| v.as_array())
            .and_then(|a| a.last())
            .and_then(|t| t.get("url"))
            .and_then(|u| u.as_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg"));

        let channel = entry
            .get("channel")
            .or_else(|| entry.get("uploader"))
            .and_then(|v| v.as_str())
            .unwrap_or("YouTube")
            .to_string();

        let view_num = entry.get("view_count").and_then(|v| v.as_u64());
        let view_count = view_num.map(format_views).unwrap_or_default();
        let url = entry
            .get("url")
            .and_then(|v| v.as_str())
            .map(|u| {
                if u.starts_with("http") {
                    u.to_string()
                } else {
                    format!("https://www.youtube.com/watch?v={id}")
                }
            })
            .unwrap_or_else(|| format!("https://www.youtube.com/watch?v={id}"));

        let is_short = url.contains("/shorts/");
        let duration_str = if is_live {
            "LIVE".to_string()
        } else {
            duration_sec.map(format_duration).unwrap_or_default()
        };

        out.push(SearchResult {
            id,
            title,
            url,
            thumbnail,
            duration_str,
            duration_sec,
            channel,
            view_count,
            is_live,
            is_short,
        });
    }

    let has_more = out.len() >= 15;
    Ok(SearchPage {
        results: out,
        continuation: None,
        has_more,
    })
}

pub fn format_duration(secs: u64) -> String {
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

fn format_views(v: u64) -> String {
    if v >= 1_000_000_000 {
        format!("{:.1}B views", v as f64 / 1_000_000_000.0)
    } else if v >= 1_000_000 {
        format!("{:.1}M views", v as f64 / 1_000_000.0)
    } else if v >= 1_000 {
        format!("{:.1}K views", v as f64 / 1_000.0)
    } else {
        format!("{v} views")
    }
}
