const tauri = window.__TAURI__;

async function invoke(cmd, args = {}) {
  if (!tauri?.core?.invoke) {
    throw new Error("Tauri IPC bridge unavailable");
  }
  return tauri.core.invoke(cmd, args);
}

async function listen(event, handler) {
  if (!tauri?.event?.listen) {
    return () => {};
  }
  return tauri.event.listen(event, handler);
}

export const api = {
  appReady: () => invoke("app_ready"),
  minimizeToTray: () => invoke("minimize_to_tray"),
  searchYouTube: (query) => invoke("search_youtube", { query }),
  searchYouTubePage: (query, continuation = null, offset = 0) =>
    invoke("search_youtube_page", { query, continuation, offset }),
  inspectMedia: (url) => invoke("inspect_media", { url }),
  startDownload: (req) => invoke("start_download", { req }),
  startBatchDownload: (reqs) => invoke("start_batch_download", { reqs }),
  cancelDownload: (jobId) => invoke("cancel_download", { jobId }),
  pauseDownload: (jobId) => invoke("pause_download", { jobId }),
  resumeDownload: (jobId) => invoke("resume_download", { jobId }),
  retryDownload: (jobId) => invoke("retry_download", { jobId }),
  getActiveDownloads: () => invoke("get_active_downloads"),
  getHistory: () => invoke("get_history"),
  deleteHistoryItem: (id, deleteFile) => invoke("delete_history_item", { id, deleteFile }),
  checkDuplicateDownload: (url) => invoke("check_duplicate_download", { url }),
  downloadThumbnailOnly: (url, title, thumbnailUrl) =>
    invoke("download_thumbnail_only", { url, title, thumbnailUrl }),
  downloadSubtitlesOnly: (url, title, subtitleMode, subtitleLangs) =>
    invoke("download_subtitles_only", { url, title, subtitleMode, subtitleLangs }),
  getClipboardReady: () => invoke("get_clipboard_ready"),
  clearClipboardReady: () => invoke("clear_clipboard_ready"),
  openFile: (path) => invoke("open_file", { path }),
  openInExplorer: (path) => invoke("open_in_explorer", { path }),
  openDownloadFolder: () => invoke("open_download_folder"),
  getSettings: () => invoke("get_settings"),
  saveSettings: (settings) => invoke("save_settings", { settings }),
  pickDownloadFolder: () => invoke("pick_download_folder"),
  pickCookiesFile: () => invoke("pick_cookies_file"),
  getSystemStatus: () => invoke("get_system_status"),
  checkAppUpdate: () => invoke("check_app_update"),
  installAppUpdate: (downloadUrl) => invoke("install_app_update", { downloadUrl }),
  confirmCloseAction: (action) => invoke("confirm_close_action", { action }),
  listen,
};
