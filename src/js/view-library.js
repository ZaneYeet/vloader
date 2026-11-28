import { api } from "./api.js";
import { refreshAllOpticalEffects } from "./optical-effects.js";
import { escapeHtml, formatBytes, safeMediaUrl } from "./view-link.js";

export function createLibraryView() {
  const gridEl = document.getElementById("library-grid");
  const filterInput = document.getElementById("library-filter-input");
  const openFolderBtn = document.getElementById("library-open-folder-btn");
  let historyItems = [];
  let pendingDeleteItem = null;

  openFolderBtn?.addEventListener("click", () => {
    api.openDownloadFolder().catch((e) => alert(String(e)));
  });

  const deleteModal = document.createElement("div");
  deleteModal.className = "modal-backdrop hidden";
  deleteModal.innerHTML = `
    <div class="modal-sheet glass-bezel" style="max-width:460px;">
      <span class="micro-label">Remove Archive Entry</span>
      <h2 class="editorial-title" style="font-size:28px;">Delete download?</h2>
      <p id="lib-del-title" style="color:var(--text-secondary);font-size:13px;"></p>
      <div style="display:flex;flex-wrap:wrap;gap:10px;justify-content:flex-end;margin-top:6px;">
        <button id="lib-del-cancel" type="button" class="btn-pill">Cancel</button>
        <button id="lib-del-history" type="button" class="btn-pill">Remove from History</button>
        <button id="lib-del-disk" type="button" class="btn-pill primary">Delete File from Disk</button>
      </div>
    </div>
  `;
  document.getElementById("app-shell").appendChild(deleteModal);

  const delTitleEl = deleteModal.querySelector("#lib-del-title");
  deleteModal.querySelector("#lib-del-cancel").addEventListener("click", () => {
    pendingDeleteItem = null;
    deleteModal.classList.add("hidden");
  });
  deleteModal.addEventListener("click", (e) => {
    if (e.target === deleteModal) {
      pendingDeleteItem = null;
      deleteModal.classList.add("hidden");
    }
  });
  deleteModal.querySelector("#lib-del-history").addEventListener("click", async () => {
    if (!pendingDeleteItem) return;
    historyItems = await api.deleteHistoryItem(pendingDeleteItem.id, false);
    pendingDeleteItem = null;
    deleteModal.classList.add("hidden");
    render();
  });
  deleteModal.querySelector("#lib-del-disk").addEventListener("click", async () => {
    if (!pendingDeleteItem) return;
    historyItems = await api.deleteHistoryItem(pendingDeleteItem.id, true);
    pendingDeleteItem = null;
    deleteModal.classList.add("hidden");
    render();
  });

  async function refresh() {
    try {
      historyItems = (await api.getHistory()) || [];
      render();
    } catch {}
  }

  function render() {
    const q = filterInput.value.trim().toLowerCase();
    const filtered = q
      ? historyItems.filter(
          (item) =>
            item.title.toLowerCase().includes(q) ||
            item.channel.toLowerCase().includes(q) ||
            item.format_badge.toLowerCase().includes(q)
        )
      : historyItems;

    if (!filtered.length) {
      gridEl.innerHTML = `<div class="empty-state" style="grid-column:1/-1;">${
        q ? "No matching downloads in library." : "Completed downloads will appear here."
      }</div>`;
      return;
    }

    gridEl.innerHTML = filtered
      .map(
        (item) => `
      <article class="media-card glass-bezel glass-sheen" data-id="${escapeHtml(item.id)}">
        <div class="media-thumb-wrap">
          <img class="media-thumb" loading="lazy" src="${escapeHtml(safeMediaUrl(item.thumbnail))}" alt="" />
          <span class="duration-pill">${escapeHtml(item.duration_str || "MEDIA")}</span>
        </div>
        <div class="media-card-body">
          <div class="media-title">${escapeHtml(item.title)}</div>
          <div class="media-meta">
            <span class="glass-chip" style="padding:2px 8px;font-size:10px;">${escapeHtml(item.format_badge)}</span>
            <span>${escapeHtml(formatBytes(item.file_size))}</span>
          </div>
          <div class="media-card-actions">
            <button type="button" class="btn-pill open-file-btn" data-path="${escapeHtml(item.file_path)}">Open File</button>
            <div style="display:flex;gap:6px;">
              <button type="button" class="btn-circle open-folder-btn" data-path="${escapeHtml(item.file_path)}" title="Open Folder">
                <svg viewBox="0 0 24 24"><path d="M3 7a2 2 0 0 1 2-2h5l2 2h7a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/></svg>
              </button>
              <button type="button" class="btn-circle del-history-btn" data-id="${escapeHtml(item.id)}" title="Delete">
                <svg viewBox="0 0 24 24"><path d="M3 6h18"/><path d="M8 6V4h8v2"/><path d="M19 6l-1 14H6L5 6"/></svg>
              </button>
            </div>
          </div>
        </div>
      </article>
    `
      )
      .join("");

    gridEl.querySelectorAll(".open-file-btn").forEach((btn) => {
      btn.addEventListener("click", () => api.openFile(btn.dataset.path).catch((e) => alert(String(e))));
    });
    gridEl.querySelectorAll(".open-folder-btn").forEach((btn) => {
      btn.addEventListener("click", () => api.openInExplorer(btn.dataset.path).catch((e) => alert(String(e))));
    });
    gridEl.querySelectorAll(".del-history-btn").forEach((btn) => {
      btn.addEventListener("click", () => {
        const found = historyItems.find((x) => x.id === btn.dataset.id);
        if (!found) return;
        pendingDeleteItem = found;
        delTitleEl.textContent = found.title;
        deleteModal.classList.remove("hidden");
      });
    });

    refreshAllOpticalEffects(gridEl);
  }

  filterInput.addEventListener("input", render);

  return { refresh };
}
