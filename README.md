# Vloader

> **100% Vibecoded FOSS** — A lightweight, ultrafast media downloader for YouTube, Instagram, X/Twitter, and 50+ websites.

**Vloader** is a modern **yt-dlp GUI** built in **Rust** (Tauri v2) with a **Monochrome True Liquid Glass** AMOLED interface. Designed for maximum throughput and minimal footprint, it uses a **maximum of ~80 MB RAM** while giving you **extreme download customisability without touching a single CLI command**.

---

## Screenshots

| Search & Link Hero | Active Downloads | Settings & Diagnostics |
| :---: | :---: | :---: |
| ![Vloader Search & Link](docs/screenshots/search.png) | ![Vloader Active Downloads](docs/screenshots/downloads.png) | ![Vloader Settings](docs/screenshots/settings.png) |

---

## Extreme Customisability — Zero CLI Required

Every power-user `yt-dlp` & `ffmpeg` capability is exposed through clean visual controls:

- **One-Click Media, Audio, Subtitles & Thumbnails:** Download full video+audio, extract **audio-only** (`MP3`, `M4A`, `Opus`), grab **subtitles only** (`SRT`/`VTT`, single language or all), or save **high-res thumbnails** directly — no terminal flags needed.
- **Per-Stream Format & Multi-Audio Track Picker:** Visually inspect every available resolution, FPS, codec (`H.264`, `VP9`, `AV1`, `AAC`, `Opus`), and file size, or bundle multiple audio language tracks into `MKV`.
- **Smart Editing & Cleanup Toggles:** Remove SponsorBlock segments, skip intros/outros, split by chapters, trim exact clip ranges (`Start` / `End`), or auto-recode to compatible `H.264/AAC` MP4.
- **Playlist & Batch Queue Overrides:** Select specific playlist items and apply custom per-video overrides or shared batch defaults.
- **Optional Power-User Escape Hatch:** Need a niche flag? Preset or per-job custom `yt-dlp` flags are still available in the Inspector & Settings.

---

## Highlights

- **Vibecoded & Open Source (MIT):** Built rapidly with AI-assisted engineering and clean, idiomatic Rust + vanilla JS/CSS.
- **50+ Supported Platforms:** Powered by `yt-dlp` — supports YouTube, YouTube Music, TikTok, Instagram, X/Twitter, Twitch, Vimeo, Reddit, SoundCloud, Facebook, Bilibili, and 1,000+ more sites.
- **Built in Rust (~80 MB Max RAM):** Native Win32/WebView2 + Tokio async backend with zero Electron bloat.
- **Ultrafast Parallel Downloads:**
  - **Two-Stage Pipeline:** Network downloads (up to 5 concurrent jobs, hard-capped at 2 simultaneous YouTube jobs to avoid `429`/`403` rate limits) immediately release network slots to a separate 2-worker FFmpeg post-processing pool.
  - **Smart `yt-dlp` Acceleration:** `--concurrent-fragments` (1–8, default `6`), `--http-chunk-size 10M`, `--throttled-rate 150K`, `--force-ipv4`, playlist/batch jitter guardrails, and optional `aria2c` multi-connection support.
- **Hardware-Accelerated Transcoding:** Auto-detects `h264_nvenc`, `h264_amf`, `h264_qsv`, or `libx264`.
- **Native Windows Experience:** AMOLED Black & Windows Acrylic Glass custom installer, Windows Toast notifications on download completion, system tray integration, and clipboard URL watcher.

---

## Building from Source (Windows)

### Prerequisites
- [Rust](https://rustup.rs/) (stable)
- `tauri-cli` (`cargo install tauri-cli --version "^2"`)
- Standalone Windows binaries in `src-tauri/resources/bin/` (or available on `PATH`):
  - `yt-dlp.exe`
  - `ffmpeg.exe` & `ffprobe.exe` (static/essentials build)
  - *(Optional)* `aria2c.exe` for multi-connection HTTP acceleration

### Run & Bundle
```powershell
# Run tests
cargo test --manifest-path src-tauri/Cargo.toml

# Build helper + NSIS setup installer
cargo build --release --bin vloader-fx --manifest-path src-tauri/Cargo.toml
cargo tauri build --bundles nsis
```

---

## License

Licensed under the [MIT License](LICENSE).
