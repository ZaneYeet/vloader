pub mod antibot;
pub mod clipboard;
pub mod downloader;
pub mod inspect;
pub mod models;
pub mod process;
pub mod search;
pub mod storage;
pub mod system;
pub mod updater;
pub mod window;

use downloader::DownloadManager;
use models::{
    AppSettings, ClipboardReadyEvent, DownloadJobState, DownloadRequest, HistoryItem,
    InspectResponse, SearchPage, SearchResult, SystemStatus,
};
use process::JobManager;
use std::sync::Arc;
use storage::Storage;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, State, WebviewWindow, WindowEvent};
use tauri_plugin_dialog::DialogExt;
use tokio::sync::RwLock;

pub struct AppState {
    pub job_manager: Arc<JobManager>,
    pub storage: Arc<Storage>,
    pub download_manager: Arc<DownloadManager>,
    pub hw_encoder: Arc<RwLock<String>>,
    pub clipboard_ready: Arc<RwLock<Option<ClipboardReadyEvent>>>,
}

#[tauri::command]
fn app_ready(window: WebviewWindow) {
    window::reveal_window(&window);
}

#[tauri::command]
fn minimize_to_tray(app: AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.hide();
    }
}

#[tauri::command]
async fn check_duplicate_download(
    state: State<'_, AppState>,
    url: String,
) -> Result<Option<HistoryItem>, String> {
    Ok(state.storage.find_history_by_url(&url).await)
}

#[tauri::command]
async fn download_thumbnail_only(
    app: AppHandle,
    state: State<'_, AppState>,
    url: String,
    title: String,
    thumbnail_url: String,
) -> Result<String, String> {
    downloader::download_thumbnail_only(
        &app,
        &state.storage,
        &state.job_manager,
        &url,
        &title,
        &thumbnail_url,
    )
    .await
}

#[tauri::command]
async fn download_subtitles_only(
    app: AppHandle,
    state: State<'_, AppState>,
    url: String,
    title: String,
    subtitle_mode: String,
    subtitle_langs: Vec<String>,
) -> Result<String, String> {
    downloader::download_subtitles_only(
        &app,
        &state.storage,
        &state.job_manager,
        &url,
        &title,
        &subtitle_mode,
        &subtitle_langs,
    )
    .await
}

#[tauri::command]
async fn get_clipboard_ready(
    state: State<'_, AppState>,
) -> Result<Option<ClipboardReadyEvent>, String> {
    Ok(state.clipboard_ready.read().await.clone())
}

#[tauri::command]
async fn clear_clipboard_ready(state: State<'_, AppState>) -> Result<(), String> {
    *state.clipboard_ready.write().await = None;
    Ok(())
}

#[tauri::command]
async fn search_youtube(
    app: AppHandle,
    state: State<'_, AppState>,
    query: String,
) -> Result<Vec<SearchResult>, String> {
    let binaries = system::resolve_binaries(&app);
    search::search_youtube(&state.job_manager, &binaries, &query).await
}

#[tauri::command]
async fn search_youtube_page(
    app: AppHandle,
    state: State<'_, AppState>,
    query: String,
    continuation: Option<String>,
    offset: Option<usize>,
) -> Result<SearchPage, String> {
    let binaries = system::resolve_binaries(&app);
    search::search_youtube_page(
        &state.job_manager,
        &binaries,
        &query,
        continuation.as_deref(),
        offset.unwrap_or(0),
    )
    .await
}

#[tauri::command]
async fn inspect_media(
    app: AppHandle,
    state: State<'_, AppState>,
    url: String,
) -> Result<InspectResponse, String> {
    let binaries = system::resolve_binaries(&app);
    let settings = state.storage.get_settings().await;
    inspect::inspect_media(&state.job_manager, &binaries, &settings, &url).await
}

#[tauri::command]
async fn start_download(
    app: AppHandle,
    state: State<'_, AppState>,
    req: DownloadRequest,
) -> Result<String, String> {
    let hw = state.hw_encoder.read().await.clone();
    state
        .download_manager
        .enqueue_download(
            app,
            Arc::clone(&state.storage),
            Arc::clone(&state.job_manager),
            hw,
            req,
            None,
        )
        .await
}

#[tauri::command]
async fn start_batch_download(
    app: AppHandle,
    state: State<'_, AppState>,
    reqs: Vec<DownloadRequest>,
) -> Result<Vec<String>, String> {
    let hw = state.hw_encoder.read().await.clone();
    let mut ids = Vec::with_capacity(reqs.len());
    for mut req in reqs {
        req.is_batch = true;
        let id = state
            .download_manager
            .enqueue_download(
                app.clone(),
                Arc::clone(&state.storage),
                Arc::clone(&state.job_manager),
                hw.clone(),
                req,
                None,
            )
            .await?;
        ids.push(id);
    }
    Ok(ids)
}

#[tauri::command]
async fn cancel_download(
    app: AppHandle,
    state: State<'_, AppState>,
    job_id: String,
) -> Result<(), String> {
    state.download_manager.cancel_job(&app, &job_id).await
}

#[tauri::command]
async fn pause_download(
    app: AppHandle,
    state: State<'_, AppState>,
    job_id: String,
) -> Result<(), String> {
    state.download_manager.pause_job(&app, &job_id).await
}

#[tauri::command]
async fn resume_download(
    app: AppHandle,
    state: State<'_, AppState>,
    job_id: String,
) -> Result<String, String> {
    let hw = state.hw_encoder.read().await.clone();
    state
        .download_manager
        .retry_job(&app, &state.storage, &state.job_manager, &hw, &job_id)
        .await
}

#[tauri::command]
async fn open_download_folder(state: State<'_, AppState>) -> Result<(), String> {
    let settings = state.storage.get_settings().await;
    let dir = std::path::Path::new(&settings.download_dir);
    if !dir.exists() {
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("Failed to create download folder: {e}"))?;
    }
    system::open_in_explorer_native(&settings.download_dir)
}

#[tauri::command]
async fn retry_download(
    app: AppHandle,
    state: State<'_, AppState>,
    job_id: String,
) -> Result<String, String> {
    let hw = state.hw_encoder.read().await.clone();
    state
        .download_manager
        .retry_job(&app, &state.storage, &state.job_manager, &hw, &job_id)
        .await
}

#[tauri::command]
async fn get_active_downloads(state: State<'_, AppState>) -> Result<Vec<DownloadJobState>, String> {
    Ok(state.download_manager.get_jobs().await)
}

#[tauri::command]
async fn get_history(state: State<'_, AppState>) -> Result<Vec<HistoryItem>, String> {
    Ok(state.storage.get_history().await)
}

#[tauri::command]
async fn delete_history_item(
    state: State<'_, AppState>,
    id: String,
    delete_file: bool,
) -> Result<Vec<HistoryItem>, String> {
    state.storage.delete_history_item(&id, delete_file).await
}

#[tauri::command]
async fn open_file(path: String) -> Result<(), String> {
    system::open_file_native(&path)
}

#[tauri::command]
async fn open_in_explorer(path: String) -> Result<(), String> {
    system::open_in_explorer_native(&path)
}

#[tauri::command]
async fn get_settings(state: State<'_, AppState>) -> Result<AppSettings, String> {
    Ok(state.storage.get_settings().await)
}

#[tauri::command]
async fn save_settings(
    state: State<'_, AppState>,
    settings: AppSettings,
) -> Result<AppSettings, String> {
    let saved = state.storage.save_settings(settings).await?;
    state
        .download_manager
        .update_concurrency(saved.max_concurrent_downloads)
        .await;
    Ok(saved)
}

#[tauri::command]
async fn pick_download_folder(app: AppHandle) -> Result<Option<String>, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .set_title("Choose Vloader Download Directory")
        .pick_folder(move |folder_path| {
            let resolved = folder_path.map(|fp| {
                fp.into_path()
                    .map(|pb| pb.to_string_lossy().to_string())
                    .unwrap_or_else(|e| e.to_string())
            });
            let _ = tx.send(resolved);
        });

    rx.await
        .map_err(|_| "Folder picker was interrupted".to_string())
}

#[tauri::command]
async fn pick_cookies_file(app: AppHandle) -> Result<Option<String>, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .set_title("Select Netscape cookies.txt File")
        .add_filter("Cookies File", &["txt"])
        .pick_file(move |file_path| {
            let resolved = file_path.map(|fp| {
                fp.into_path()
                    .map(|pb| pb.to_string_lossy().to_string())
                    .unwrap_or_else(|e| e.to_string())
            });
            let _ = tx.send(resolved);
        });

    rx.await
        .map_err(|_| "File picker was interrupted".to_string())
}

#[tauri::command]
async fn get_system_status(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<SystemStatus, String> {
    let settings = state.storage.get_settings().await;
    let hw = state.hw_encoder.read().await.clone();
    Ok(system::build_system_status(&app, &settings.download_dir, &hw))
}

#[tauri::command]
async fn check_app_update() -> Result<updater::UpdateCheckResult, String> {
    updater::check_for_update().await
}

#[tauri::command]
async fn install_app_update(
    app: AppHandle,
    state: State<'_, AppState>,
    download_url: String,
) -> Result<(), String> {
    updater::download_and_launch_update(&app, &download_url).await?;
    let dm = Arc::clone(&state.download_manager);
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        dm.cancel_all().await;
        tokio::time::sleep(std::time::Duration::from_millis(180)).await;
        handle.exit(0);
        std::process::exit(0);
    });
    Ok(())
}

#[tauri::command]
async fn confirm_close_action(
    app: AppHandle,
    state: State<'_, AppState>,
    action: String,
) -> Result<(), String> {
    match action.as_str() {
        "minimize_tray" => {
            if let Some(win) = app.get_webview_window("main") {
                let _ = win.hide();
            }
        }
        "cancel_and_quit" => {
            state.download_manager.cancel_all().await;
            app.exit(0);
        }
        "keep_running" => {
            // Dismiss modal and keep window open & downloads running
        }
        _ => {}
    }
    Ok(())
}

fn setup_tray(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let show_item = MenuItem::with_id(app, "show", "Open Vloader", true, None::<&str>)?;
    let quit_item = MenuItem::with_id(app, "quit", "Quit Vloader", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show_item, &quit_item])?;

    let mut builder = TrayIconBuilder::with_id("vloader-tray")
        .menu(&menu)
        .tooltip("Vloader")
        .on_menu_event(|app, event| match event.id.as_ref() {
            "show" => {
                if let Some(win) = app.get_webview_window("main") {
                    let _ = win.show();
                    let _ = win.unminimize();
                    let _ = win.set_focus();
                }
            }
            "quit" => {
                let state = app.state::<AppState>();
                let dm = Arc::clone(&state.download_manager);
                let handle = app.clone();
                tauri::async_runtime::spawn(async move {
                    dm.cancel_all().await;
                    tokio::time::sleep(std::time::Duration::from_millis(120)).await;
                    handle.exit(0);
                    std::process::exit(0);
                });
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                ..
            } = event
            {
                let app = tray.app_handle();
                if let Some(win) = app.get_webview_window("main") {
                    let _ = win.show();
                    let _ = win.unminimize();
                    let _ = win.set_focus();
                }
            }
        });

    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }

    builder.build(app)?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let job_manager = Arc::new(JobManager::new().expect("Failed to initialize JobManager"));

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(move |app| {
            let app_data_dir = app
                .path()
                .app_data_dir()
                .unwrap_or_else(|_| std::env::temp_dir().join("vloader"));
            let storage = Arc::new(Storage::new(app_data_dir)?);
            let initial_settings = tauri::async_runtime::block_on(storage.get_settings());
            let download_manager = Arc::new(DownloadManager::new(
                initial_settings.max_concurrent_downloads,
            ));
            let hw_encoder = Arc::new(RwLock::new("libx264".to_string()));
            let clipboard_ready = Arc::new(RwLock::new(None));

            app.manage(AppState {
                job_manager: Arc::clone(&job_manager),
                storage: Arc::clone(&storage),
                download_manager: Arc::clone(&download_manager),
                hw_encoder: Arc::clone(&hw_encoder),
                clipboard_ready: Arc::clone(&clipboard_ready),
            });

            if let Some(main_win) = app.get_webview_window("main") {
                window::apply_dark_chrome(&main_win);
                let app_handle = app.handle().clone();
                let dm_clone = Arc::clone(&download_manager);
                let win_clone = main_win.clone();
                main_win.on_window_event(move |event| {
                    if let WindowEvent::CloseRequested { api, .. } = event {
                        if dm_clone.active_count() > 0 {
                            api.prevent_close();
                            let _ = win_clone.hide();
                        } else {
                            app_handle.exit(0);
                        }
                    }
                });
            }

            let _ = setup_tray(app.handle());

            // Cache hardware encoder asynchronously after initial UI paint
            let app_handle = app.handle().clone();
            let jm_clone = Arc::clone(&job_manager);
            let hw_clone = Arc::clone(&hw_encoder);
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
                let bins = system::resolve_binaries(&app_handle);
                let detected =
                    system::detect_hw_encoder(&jm_clone, bins.ffmpeg.path.as_deref()).await;
                *hw_clone.write().await = detected;
            });

            // Background clipboard watcher for auto-inspecting copied media URLs
            clipboard::spawn_clipboard_watcher(
                app.handle().clone(),
                Arc::clone(&storage),
                Arc::clone(&job_manager),
                Arc::clone(&clipboard_ready),
            );

            // Silent background yt-dlp self-update
            let update_app = app.handle().clone();
            let update_jm = Arc::clone(&job_manager);
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_secs(4)).await;
                let bins = system::resolve_binaries(&update_app);
                if let Some(ytdlp) = bins.yt_dlp.path.as_deref() {
                    let _ = process::run_hidden_capture(&update_jm, ytdlp, ["-U"]).await;
                }
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            app_ready,
            minimize_to_tray,
            search_youtube,
            search_youtube_page,
            inspect_media,
            start_download,
            start_batch_download,
            cancel_download,
            pause_download,
            resume_download,
            retry_download,
            get_active_downloads,
            get_history,
            delete_history_item,
            check_duplicate_download,
            download_thumbnail_only,
            download_subtitles_only,
            get_clipboard_ready,
            clear_clipboard_ready,
            open_file,
            open_in_explorer,
            open_download_folder,
            get_settings,
            save_settings,
            pick_download_folder,
            pick_cookies_file,
            get_system_status,
            check_app_update,
            install_app_update,
            confirm_close_action,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Vloader");
}
