import { api } from "./api.js";
import { escapeHtml, formatBytes, safeMediaUrl } from "./view-link.js";

export function createDownloadsView({ onJobsChanged, onBotGate }) {
  const gridEl = document.getElementById("downloads-grid");
  const summaryPill = document.getElementById("downloads-summary-pill");
  const openFolderBtn = document.getElementById("downloads-open-folder-btn");
  const logModal = document.getElementById("log-modal");
  const logModalTitle = document.getElementById("log-modal-title");
  const logModalPre = document.getElementById("log-modal-pre");
  const copyLogBtn = document.getElementById("copy-log-btn");
  const closeLogBtn = document.getElementById("close-log-btn");
  const toastContainer = document.getElementById("toast-container");

  const jobs = new Map();
  let openLogJobId = null;

  openFolderBtn?.addEventListener("click", () => {
    api.openDownloadFolder().catch((e) => alert(String(e)));
  });

  async function syncInitial() {
    try {
      const list = await api.getActiveDownloads();
      jobs.clear();
      list
        .filter((j) => j.status !== "cancelled" && j.status !== "completed")
        .forEach((j) => jobs.set(j.job_id, j));
      render();
      notifySummary();
    } catch {}
  }

  function upsertJobFromState(job) {
    jobs.set(job.job_id, job);
    render();
    notifySummary();
  }

  function handleProgress(ev) {
    if (ev.status === "cancelled" || ev.status === "completed") {
      if (jobs.delete(ev.job_id)) {
        render();
        notifySummary();
      }
      return;
    }
    const existing = jobs.get(ev.job_id);
    if (!existing) {
      syncInitial();
      return;
    }
    const prevStatus = existing.status;
    existing.status = ev.status;
    existing.progress_pct = ev.progress_pct;
    existing.speed = ev.speed;
    existing.eta = ev.eta;
    existing.downloaded_bytes = ev.downloaded_bytes;
    existing.total_bytes = ev.total_bytes;
    existing.status_line = ev.status_line;
    existing.elapsed_str = ev.elapsed_str;

    if (prevStatus !== ev.status) {
      render();
    } else {
      updateCardInPlace(existing);
    }
    notifySummary();
  }

  function handleCancelled(ev) {
    if (!ev?.job_id) return;
    if (jobs.delete(ev.job_id)) {
      render();
      notifySummary();
    }
  }

  function handleLog(ev) {
    const existing = jobs.get(ev.job_id);
    if (existing) {
      existing.logs = existing.logs || [];
      existing.logs.push(ev.line);
      if (existing.logs.length > 800) existing.logs.shift();
      if (openLogJobId === ev.job_id && !logModal.classList.contains("hidden")) {
        logModalPre.textContent = existing.logs.join("\n");
        logModalPre.scrollTop = logModalPre.scrollHeight;
      }
    }
  }

  function handleComplete(ev) {
    jobs.delete(ev.job_id);
    render();
    notifySummary();
    showCompletionToast(ev.title, ev.format_badge, ev.output_path);
  }

  function handleError(ev) {
    const existing = jobs.get(ev.job_id);
    if (existing) {
      existing.status = "error";
      existing.error_summary = ev.summary;
      existing.status_line = ev.summary;
      render();
    }
    notifySummary();
  }

  function notifySummary() {
    const list = Array.from(jobs.values());
    const active = list.filter((j) =>
      ["queued", "downloading", "processing"].includes(j.status)
    );
    summaryPill.textContent = `${active.length} active`;
    onJobsChanged(active);
  }

  function isIndeterminate(job) {
    return (
      job.status === "queued" ||
      job.status === "processing" ||
      job.is_live ||
      (job.status === "downloading" && (!job.progress_pct || job.progress_pct <= 0.1))
    );
  }

  function updateCardInPlace(job) {
    const card = gridEl.querySelector(`[data-job-id="${CSS.escape(job.job_id)}"]`);
    if (!card || job.status === "error") {
      render();
      return;
    }
    const colorImg = card.querySelector(".dl-thumb-color");
    if (colorImg) {
      colorImg.style.setProperty("--progress", `${job.progress_pct.toFixed(1)}%`);
    }
    const pctOverlay = card.querySelector(".dl-progress-overlay");
    if (pctOverlay) {
      pctOverlay.textContent = job.is_live
        ? `LIVE · ${job.elapsed_str || "00:00:00"}`
        : job.status === "paused"
          ? `PAUSED · ${job.progress_pct.toFixed(1)}%`
          : `${job.progress_pct.toFixed(1)}%`;
    }
    const barFill = card.querySelector(".dl-progress-fill");
    if (barFill) {
      const indet = isIndeterminate(job);
      barFill.classList.toggle("is-indeterminate", indet);
      if (!indet) {
        barFill.style.width = `${Math.min(100, Math.max(0, job.progress_pct)).toFixed(1)}%`;
      }
    }
    const statusMono = card.querySelector(".dl-status-mono");
    if (statusMono) statusMono.textContent = job.status_line;
    const speedEl = card.querySelector(".dl-speed");
    if (speedEl) {
      const sizeStr = job.total_bytes
        ? `${formatBytes(job.downloaded_bytes)} / ${formatBytes(job.total_bytes)}`
        : formatBytes(job.downloaded_bytes);
      speedEl.textContent = [job.speed, job.eta ? `ETA ${job.eta}` : "", sizeStr]
        .filter(Boolean)
        .join(" · ");
    }
  }

  function render() {
    const list = Array.from(jobs.values());
    if (!list.length) {
      gridEl.innerHTML = `<div class="empty-state" style="grid-column:1/-1;">No active downloads. Search or paste a URL to start.</div>`;
      return;
    }

    gridEl.innerHTML = list
      .map((job) => {
        if (job.status === "error") {
          const rawErr = job.error_summary || "Unknown error occurred.";
          const isBotGate = rawErr.includes("BOT_GATE:");
          const displayErr = rawErr.replace(/^BOT_GATE:\s*/, "");
          return `
            <article class="dl-card glass-bezel is-error" data-job-id="${escapeHtml(job.job_id)}">
              <div style="display:flex;align-items:center;justify-content:space-between;gap:8px;">
                <span class="dl-error-badge">${isBotGate ? "Verification Needed" : "Download Failed"}</span>
                <span class="micro-label">${escapeHtml(job.format_badge)}</span>
              </div>
              <div style="font-size:14px;font-weight:600;line-height:1.35;">${escapeHtml(job.title)}</div>
              <div class="dl-error-summary">${escapeHtml(displayErr)}</div>
              <div class="dl-card-footer">
                <button type="button" class="btn-pill open-log-btn" data-id="${escapeHtml(job.job_id)}">Open Full Log</button>
                <div style="display:flex;gap:8px;">
                  ${
                    isBotGate
                      ? `<button type="button" class="btn-pill primary fix-bot-btn" data-id="${escapeHtml(job.job_id)}">Fix &amp; Retry</button>`
                      : `<button type="button" class="btn-pill primary retry-job-btn" data-id="${escapeHtml(job.job_id)}">Retry</button>`
                  }
                  <button type="button" class="btn-circle remove-job-btn" data-id="${escapeHtml(job.job_id)}" title="Dismiss">
                    <svg viewBox="0 0 24 24"><path d="M18 6 6 18M6 6l12 12"/></svg>
                  </button>
                </div>
              </div>
            </article>
          `;
        }

        const isActive = ["queued", "downloading", "processing"].includes(job.status);
        const isPaused = job.status === "paused";
        const indet = isIndeterminate(job);
        const sizeStr = job.total_bytes
          ? `${formatBytes(job.downloaded_bytes)} / ${formatBytes(job.total_bytes)}`
          : formatBytes(job.downloaded_bytes);
        const metrics = [job.speed, job.eta ? `ETA ${job.eta}` : "", sizeStr]
          .filter(Boolean)
          .join(" · ");

        return `
          <article class="dl-card glass-bezel ${isActive ? "is-active-rim" : ""}" data-job-id="${escapeHtml(job.job_id)}">
            <div class="dl-thumb-stage">
              <img class="dl-thumb-gray" src="${escapeHtml(safeMediaUrl(job.thumbnail))}" alt="" />
              ${
                job.is_live
                  ? `<div class="dl-thumb-shimmer"></div>`
                  : `<img class="dl-thumb-color" style="--progress:${job.progress_pct.toFixed(1)}%" src="${escapeHtml(safeMediaUrl(job.thumbnail))}" alt="" />`
              }
              <span class="dl-progress-overlay">
                ${
                  job.is_live
                    ? `LIVE · ${escapeHtml(job.elapsed_str || "00:00:00")}`
                    : isPaused
                      ? `PAUSED · ${job.progress_pct.toFixed(1)}%`
                      : `${job.progress_pct.toFixed(1)}%`
                }
              </span>
            </div>

            <div style="font-size:13.5px;font-weight:600;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;">${escapeHtml(job.title)}</div>

            <div class="dl-status-row">
              ${isActive ? `<span class="spinner-ring"></span>` : ""}
              <div class="dl-status-mono">${escapeHtml(job.status_line)}</div>
            </div>

            <div class="dl-progress-track">
              <div class="dl-progress-fill ${indet ? "is-indeterminate" : ""}" style="width:${indet ? "38" : Math.min(100, Math.max(0, job.progress_pct)).toFixed(1)}%;"></div>
            </div>

            <div class="dl-metrics-row">
              <span class="dl-speed">${escapeHtml(metrics || job.format_badge)}</span>
              <span>${escapeHtml(job.format_badge)}</span>
            </div>

            <div class="dl-card-footer">
              <button type="button" class="glass-chip open-log-btn" data-id="${escapeHtml(job.job_id)}">Logs</button>
              <div style="display:flex;gap:8px;">
                ${
                  isActive
                    ? `<button type="button" class="btn-circle pause-job-btn" data-id="${escapeHtml(job.job_id)}" title="Pause Download">
                        <svg viewBox="0 0 24 24"><rect x="6" y="5" width="4" height="14" rx="1"/><rect x="14" y="5" width="4" height="14" rx="1"/></svg>
                       </button>
                       <button type="button" class="btn-circle cancel-job-btn" data-id="${escapeHtml(job.job_id)}" title="Cancel Download">
                        <svg viewBox="0 0 24 24"><path d="M18 6 6 18M6 6l12 12"/></svg>
                       </button>`
                    : isPaused
                      ? `<button type="button" class="btn-circle resume-job-btn" data-id="${escapeHtml(job.job_id)}" title="Resume Download">
                          <svg viewBox="0 0 24 24"><polygon points="6 4 20 12 6 20 6 4"/></svg>
                         </button>
                         <button type="button" class="btn-circle cancel-job-btn" data-id="${escapeHtml(job.job_id)}" title="Cancel Download">
                          <svg viewBox="0 0 24 24"><path d="M18 6 6 18M6 6l12 12"/></svg>
                         </button>`
                      : `<button type="button" class="btn-circle remove-job-btn" data-id="${escapeHtml(job.job_id)}" title="Remove Card">
                          <svg viewBox="0 0 24 24"><path d="M18 6 6 18M6 6l12 12"/></svg>
                         </button>`
                }
              </div>
            </div>
          </article>
        `;
      })
      .join("");

    gridEl.querySelectorAll(".pause-job-btn").forEach((btn) => {
      btn.addEventListener("click", async () => {
        const id = btn.dataset.id;
        const job = jobs.get(id);
        if (job) {
          job.status = "paused";
          job.status_line = "Paused";
          job.speed = "";
          job.eta = "";
          render();
          notifySummary();
        }
        await api.pauseDownload(id).catch(() => {});
      });
    });

    gridEl.querySelectorAll(".resume-job-btn").forEach((btn) => {
      btn.addEventListener("click", async () => {
        const id = btn.dataset.id;
        await api.resumeDownload(id).catch((e) => alert(String(e)));
        await syncInitial();
      });
    });

    gridEl.querySelectorAll(".cancel-job-btn").forEach((btn) => {
      btn.addEventListener("click", async () => {
        const id = btn.dataset.id;
        jobs.delete(id);
        render();
        notifySummary();
        await api.cancelDownload(id).catch(() => {});
      });
    });

    gridEl.querySelectorAll(".retry-job-btn").forEach((btn) => {
      btn.addEventListener("click", async () => {
        await api.retryDownload(btn.dataset.id);
        await syncInitial();
      });
    });

    gridEl.querySelectorAll(".fix-bot-btn").forEach((btn) => {
      btn.addEventListener("click", () => {
        const job = jobs.get(btn.dataset.id);
        if (!job || !onBotGate) return;
        const msg = (job.error_summary || "").replace(/^BOT_GATE:\s*/, "");
        onBotGate(msg, async () => {
          await api.retryDownload(job.job_id);
          await syncInitial();
        });
      });
    });

    gridEl.querySelectorAll(".remove-job-btn").forEach((btn) => {
      btn.addEventListener("click", () => {
        jobs.delete(btn.dataset.id);
        render();
        notifySummary();
      });
    });

    gridEl.querySelectorAll(".open-log-btn").forEach((btn) => {
      btn.addEventListener("click", () => openLogModal(btn.dataset.id));
    });
  }

  function openLogModal(jobId) {
    const job = jobs.get(jobId);
    if (!job) return;
    openLogJobId = jobId;
    logModalTitle.textContent = job.title;
    logModalPre.textContent = (job.logs || []).join("\n") || "No log output captured yet.";
    logModal.classList.remove("hidden");
    logModalPre.scrollTop = logModalPre.scrollHeight;
  }

  function showCompletionToast(title, badge, outputPath, headerLabel = "Download Complete") {
    const toast = document.createElement("div");
    toast.className = "toast-pill toast-complete glass-bezel";
    toast.innerHTML = `
      <span class="toast-complete-halo">
        <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="#34d399" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round">
          <path class="svg-check-path" d="M5 13l4 4L19 7"/>
        </svg>
      </span>
      <div style="min-width:0;flex:1;">
        <div class="toast-complete-label">${escapeHtml(headerLabel)}${badge ? ` · ${escapeHtml(badge)}` : ""}</div>
        <div style="font-size:12.5px;font-weight:600;color:#ffffff;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;">${escapeHtml(title)}</div>
      </div>
      <button type="button" class="glass-chip toast-folder-btn" style="padding:4px 10px;color:#ecfdf5;border:1px solid rgba(110,231,183,0.35);">Folder</button>
    `;
    toast.querySelector(".toast-folder-btn").addEventListener("click", () => {
      if (outputPath) {
        api.openInExplorer(outputPath).catch(() => api.openDownloadFolder());
      } else {
        api.openDownloadFolder();
      }
    });
    toastContainer.appendChild(toast);
    setTimeout(() => {
      toast.style.opacity = "0";
      toast.style.transition = "opacity 240ms ease";
      setTimeout(() => toast.remove(), 250);
    }, 5000);
  }

  copyLogBtn.addEventListener("click", async () => {
    try {
      await navigator.clipboard.writeText(logModalPre.textContent);
      copyLogBtn.textContent = "Copied";
      setTimeout(() => (copyLogBtn.textContent = "Copy Log"), 1500);
    } catch {}
  });

  closeLogBtn.addEventListener("click", () => {
    openLogJobId = null;
    logModal.classList.add("hidden");
  });

  logModal.addEventListener("click", (e) => {
    if (e.target === logModal) {
      openLogJobId = null;
      logModal.classList.add("hidden");
    }
  });

  return {
    syncInitial,
    upsertJobFromState,
    handleProgress,
    handleCancelled,
    handleLog,
    handleComplete,
    handleError,
    showGreenToast: showCompletionToast,
  };
}
