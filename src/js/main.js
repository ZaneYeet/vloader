import { api } from "./api.js";
import { initEdgeRefractionMap, refreshAllOpticalEffects } from "./optical-effects.js";
import { createDownloadsView } from "./view-downloads.js";
import { createLibraryView } from "./view-library.js";
import { createLinkView, formatBytes } from "./view-link.js";
import { createSettingsView } from "./view-settings.js";

const shellEl = document.getElementById("app-shell");
const navItems = Array.from(document.querySelectorAll(".nav-item[data-view]"));
const navTrayBtn = document.getElementById("nav-tray-btn");
const views = Array.from(document.querySelectorAll(".page-view"));
const navDlBadge = document.getElementById("nav-dl-badge");

const miniVertical = document.getElementById("mini-dl-vertical");
const miniRingFill = document.getElementById("mini-ring-fill");
const miniRingPct = document.getElementById("mini-ring-pct");
const miniHorizontal = document.getElementById("mini-dl-horizontal");
const miniHThumb = document.getElementById("mini-h-thumb");
const miniHTitle = document.getElementById("mini-h-title");
const miniHStats = document.getElementById("mini-h-stats");
const miniHJump = document.getElementById("mini-h-jump");

const closeConfirmModal = document.getElementById("close-confirm-modal");
const meteredModal = document.getElementById("metered-modal");
const duplicateModal = document.getElementById("duplicate-modal");
const botAssistModal = document.getElementById("bot-assist-modal");
const dragOverlay = document.getElementById("drag-overlay");

let currentSettings = {
  nav_position: "left",
  download_dir: "",
  default_video_container: "mp4",
  default_audio_format: "mp3",
  default_subtitle_lang: "none",
  cookie_browser: "none",
  metered_behavior: "ask",
  max_concurrent_downloads: 3,
  custom_ytdlp_args: "",
  clipboard_watcher: true,
  cookies_file: "",
};

let activeViewIndex = 0;
let pendingMeteredReq = null;
let pendingDuplicateResolver = null;
let pendingBotRetryFn = null;

function applyNavPosition(pos) {
  const valid = ["left", "right", "top", "bottom"].includes(pos) ? pos : "left";
  shellEl.setAttribute("data-nav-pos", valid);
}

function navigateTo(targetViewId) {
  const nextIdx = views.findIndex((v) => v.id === targetViewId);
  if (nextIdx === -1 || nextIdx === activeViewIndex) return;

  const prevIdx = activeViewIndex;
  const dir = Math.sign(nextIdx - prevIdx); // +1 forward, -1 backward
  const prevView = views[prevIdx];
  const nextView = views[nextIdx];

  prevView.classList.remove("is-active", "enter-forward", "enter-backward");
  prevView.classList.add("is-leaving", dir > 0 ? "leave-forward" : "leave-backward");

  nextView.classList.remove("is-leaving", "leave-forward", "leave-backward", "enter-forward", "enter-backward");
  nextView.classList.add(dir > 0 ? "enter-forward" : "enter-backward");

  // Force reflow so spring enter transition triggers cleanly
  void nextView.offsetWidth;
  nextView.classList.remove("enter-forward", "enter-backward");
  nextView.classList.add("is-active");

  setTimeout(() => {
    prevView.classList.remove("is-leaving", "leave-forward", "leave-backward");
  }, 360);

  activeViewIndex = nextIdx;
  navItems.forEach((btn) => {
    btn.classList.toggle("active", btn.dataset.view === targetViewId);
  });

  if (targetViewId === "view-library") libraryView.refresh();
  if (targetViewId === "view-settings") settingsView.loadAndRender();
}

function updateMiniDownloadIndicators(activeJobs) {
  const count = activeJobs.length;
  navDlBadge.textContent = String(count);
  navDlBadge.classList.toggle("hidden", count === 0);

  if (count === 0) {
    miniVertical.classList.remove("visible");
    miniHorizontal.classList.remove("visible");
    return;
  }

  const primary = activeJobs[0];
  const avgPct = activeJobs.reduce((acc, j) => acc + (j.progress_pct || 0), 0) / count;
  const circumference = 2 * Math.PI * 14;
  const offset = circumference * (1 - Math.min(100, Math.max(0, avgPct)) / 100);

  miniRingFill.style.strokeDashoffset = offset.toFixed(2);
  miniRingPct.textContent = `${Math.round(avgPct)}%`;
  miniVertical.classList.add("visible");

  miniHThumb.src = primary.thumbnail || "";
  miniHTitle.textContent = count > 1 ? `${primary.title} (+${count - 1} more)` : primary.title;
  miniHStats.textContent = primary.is_live
    ? `LIVE · ${primary.elapsed_str}`
    : `${primary.progress_pct.toFixed(1)}%${primary.speed ? ` · ${primary.speed}` : ""}`;
  miniHorizontal.classList.add("visible");
}

function openBotAssist(message, onRetry) {
  pendingBotRetryFn = onRetry || null;
  document.getElementById("bot-assist-desc").textContent = message;
  botAssistModal.classList.remove("hidden");
}

const downloadsView = createDownloadsView({
  onJobsChanged: updateMiniDownloadIndicators,
  onBotGate: openBotAssist,
});

const libraryView = createLibraryView();

const settingsView = createSettingsView({
  getSettings: () => currentSettings,
  onSettingsUpdated: (saved) => {
    currentSettings = saved;
    applyNavPosition(saved.nav_position);
  },
});

function promptDuplicateConfirm(dup) {
  return new Promise((resolve) => {
    pendingDuplicateResolver = resolve;
    document.getElementById("dup-thumb").src = dup.thumbnail || "";
    document.getElementById("dup-title").textContent = dup.title;
    document.getElementById("dup-meta").textContent = `${dup.format_badge} · ${formatBytes(dup.file_size)}`;
    duplicateModal.classList.remove("hidden");
  });
}

async function startDownloadWithMeteredGuard(req) {
  try {
    const dup = await api.checkDuplicateDownload(req.url).catch(() => null);
    if (dup) {
      const proceed = await promptDuplicateConfirm(dup);
      if (!proceed) return false;
    }
    await api.startDownload(req);
    await downloadsView.syncInitial();
    return true;
  } catch (err) {
    const msg = String(err);
    if (msg.includes("METERED_ASK")) {
      pendingMeteredReq = req;
      meteredModal.classList.remove("hidden");
      return false;
    }
    alert(msg);
    return false;
  }
}

async function startBatchWithGuard(reqs) {
  try {
    await api.startBatchDownload(reqs);
    await downloadsView.syncInitial();
    return true;
  } catch (err) {
    const msg = String(err);
    if (msg.includes("METERED_ASK") && reqs.length) {
      pendingMeteredReq = reqs;
      meteredModal.classList.remove("hidden");
      return false;
    }
    alert(msg);
    return false;
  }
}

const linkView = createLinkView({
  getSettings: () => currentSettings,
  onStartDownload: startDownloadWithMeteredGuard,
  onStartBatch: startBatchWithGuard,
  onNavigateDownloads: () => navigateTo("view-downloading"),
  onNotifySuccess: (title, badge, path, label) =>
    downloadsView.showGreenToast(title, badge, path, label),
  onBotGate: openBotAssist,
});

// Bot Verification Assist Modal controls (Stages 3 & 4)
document.getElementById("bot-close-btn").addEventListener("click", () => {
  pendingBotRetryFn = null;
  botAssistModal.classList.add("hidden");
});
botAssistModal.addEventListener("click", (e) => {
  if (e.target === botAssistModal) {
    pendingBotRetryFn = null;
    botAssistModal.classList.add("hidden");
  }
});
botAssistModal.querySelectorAll(".bot-browser-btn").forEach((btn) => {
  btn.addEventListener("click", async () => {
    const browser = btn.dataset.browser;
    currentSettings = await api.saveSettings({
      ...currentSettings,
      cookie_browser: browser,
      cookies_file: "",
    });
    botAssistModal.classList.add("hidden");
    const retry = pendingBotRetryFn;
    pendingBotRetryFn = null;
    if (retry) await retry();
  });
});
document.getElementById("bot-import-cookies-btn").addEventListener("click", async () => {
  const picked = await api.pickCookiesFile();
  if (!picked) return;
  currentSettings = await api.saveSettings({
    ...currentSettings,
    cookies_file: picked,
  });
  botAssistModal.classList.add("hidden");
  const retry = pendingBotRetryFn;
  pendingBotRetryFn = null;
  if (retry) await retry();
});

navItems.forEach((btn) => {
  btn.addEventListener("click", () => navigateTo(btn.dataset.view));
});
navTrayBtn?.addEventListener("click", () => {
  api.minimizeToTray().catch(() => {});
});
miniVertical.addEventListener("click", () => navigateTo("view-downloading"));
miniHJump.addEventListener("click", () => navigateTo("view-downloading"));

// Duplicate download modal controls
document.getElementById("dup-cancel-btn").addEventListener("click", () => {
  duplicateModal.classList.add("hidden");
  if (pendingDuplicateResolver) {
    pendingDuplicateResolver(false);
    pendingDuplicateResolver = null;
  }
});
document.getElementById("dup-anyway-btn").addEventListener("click", () => {
  duplicateModal.classList.add("hidden");
  if (pendingDuplicateResolver) {
    pendingDuplicateResolver(true);
    pendingDuplicateResolver = null;
  }
});

// Metered modal controls
document.getElementById("metered-cancel-btn").addEventListener("click", () => {
  pendingMeteredReq = null;
  meteredModal.classList.add("hidden");
});
document.getElementById("metered-proceed-btn").addEventListener("click", async () => {
  meteredModal.classList.add("hidden");
  if (!pendingMeteredReq) return;
  if (Array.isArray(pendingMeteredReq)) {
    const flagged = pendingMeteredReq.map((r) => ({ ...r, allow_metered: true }));
    await api.startBatchDownload(flagged);
  } else {
    await api.startDownload({ ...pendingMeteredReq, allow_metered: true });
  }
  pendingMeteredReq = null;
  await downloadsView.syncInitial();
  navigateTo("view-downloading");
});

// Close confirmation modal controls
document.getElementById("close-keep-btn").addEventListener("click", () => {
  closeConfirmModal.classList.add("hidden");
  api.confirmCloseAction("keep_running");
});
document.getElementById("close-cancel-quit-btn").addEventListener("click", () => {
  closeConfirmModal.classList.add("hidden");
  api.confirmCloseAction("cancel_and_quit");
});
document.getElementById("close-tray-btn").addEventListener("click", () => {
  closeConfirmModal.classList.add("hidden");
  api.confirmCloseAction("minimize_tray");
});

// HTML5 + Native Tauri Drag & Drop URL support
window.addEventListener("dragenter", (e) => {
  e.preventDefault();
  dragOverlay.classList.remove("hidden");
});
window.addEventListener("dragover", (e) => {
  e.preventDefault();
});
window.addEventListener("dragleave", (e) => {
  if (e.relatedTarget === null) {
    dragOverlay.classList.add("hidden");
  }
});
window.addEventListener("drop", (e) => {
  e.preventDefault();
  dragOverlay.classList.add("hidden");
  const text = e.dataTransfer?.getData("text/uri-list") || e.dataTransfer?.getData("text/plain");
  if (text && /^https?:\/\//i.test(text.trim())) {
    navigateTo("view-link");
    linkView.inspectDroppedUrl(text.trim());
  }
});

async function bootstrap() {
  initEdgeRefractionMap();
  refreshAllOpticalEffects();

  const settingsPromise = api
    .getSettings()
    .then((s) => {
      currentSettings = s;
      applyNavPosition(s.nav_position || "left");
    })
    .catch(() => {});

  const listenersPromise = Promise.all([
    api.listen("download:progress", (e) => downloadsView.handleProgress(e.payload)),
    api.listen("download:cancelled", (e) => downloadsView.handleCancelled(e.payload)),
    api.listen("download:log", (e) => downloadsView.handleLog(e.payload)),
    api.listen("download:complete", (e) => {
      downloadsView.handleComplete(e.payload);
      libraryView.refresh();
    }),
    api.listen("download:error", (e) => downloadsView.handleError(e.payload)),
    api.listen("clipboard:media-ready", (e) => {
      linkView.handleClipboardReady(e.payload);
      api.clearClipboardReady().catch(() => {});
    }),
    api.listen("app:close-confirm", (e) => {
      document.getElementById("close-confirm-desc").textContent =
        `${e.payload} active download(s) are still running. Choose how Vloader should handle the queue.`;
      closeConfirmModal.classList.remove("hidden");
    }),
    api.listen("tauri://drag-drop", (e) => {
      dragOverlay.classList.add("hidden");
      const paths = e.payload?.paths || [];
      const candidate = paths.find((p) => /^https?:\/\//i.test(p));
      if (candidate) {
        navigateTo("view-link");
        linkView.inspectDroppedUrl(candidate);
      }
    }),
  ]);

  await Promise.all([settingsPromise, listenersPromise]);

  // Reveal main window immediately after settings + first paint (zero white flash)
  requestAnimationFrame(() => {
    requestAnimationFrame(() => {
      api.appReady().catch(() => {});
    });
  });

  // Hydrate secondary views & clipboard state in parallel after reveal
  const checkPendingClipboard = async () => {
    try {
      const pending = await api.getClipboardReady();
      if (pending) {
        linkView.handleClipboardReady(pending);
        await api.clearClipboardReady();
      }
    } catch {}
  };
  window.addEventListener("focus", checkPendingClipboard);
  Promise.all([downloadsView.syncInitial(), libraryView.refresh(), checkPendingClipboard()]).catch(
    () => {}
  );

  // Non-blocking startup check for newer GitHub Releases
  setTimeout(async () => {
    try {
      const upd = await api.checkAppUpdate();
      if (upd?.update_available) {
        downloadsView.showGreenToast(
          `Vloader v${upd.latest_version} available in Settings`,
          "UPDATE",
          null,
          "App Update Ready"
        );
      }
    } catch {}
  }, 3500);
}

bootstrap();
