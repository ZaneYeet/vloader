import { api } from "./api.js";
import { refreshAllOpticalEffects } from "./optical-effects.js";

const RECENT_KEY = "vloader_recent_searches";

export function escapeHtml(str) {
  return String(str ?? "")
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

export function safeMediaUrl(url) {
  const s = String(url ?? "").trim();
  return /^https?:\/\//i.test(s) ? s : "";
}

export function formatBytes(bytes, estimated = false) {
  if (!bytes || bytes <= 0) return "Unknown";
  const units = ["B", "KB", "MB", "GB"];
  let val = bytes;
  let i = 0;
  while (val >= 1024 && i < units.length - 1) {
    val /= 1024;
    i++;
  }
  const formatted = `${val >= 100 ? val.toFixed(0) : val.toFixed(1)} ${units[i]}`;
  return estimated ? `~${formatted}` : formatted;
}

export function sanitizeWinTitle(raw) {
  const forbidden = /[:*?"<>|/\\]/g;
  const cleaned = raw.replace(forbidden, "_").replace(/^[.\s]+|[.\s]+$/g, "");
  return {
    value: cleaned || "video",
    modified: cleaned !== raw,
  };
}

export function createLinkView({
  getSettings,
  onStartDownload,
  onStartBatch,
  onNavigateDownloads,
  onNotifySuccess,
  onBotGate,
}) {
  const viewLinkSection = document.getElementById("view-link");
  const heroEl = document.getElementById("link-hero");
  const formEl = document.getElementById("search-form");
  const inputEl = document.getElementById("universal-input");
  const clearBtn = document.getElementById("clear-input-btn");
  const submitBtn = document.getElementById("search-submit-btn");
  const errorEl = document.getElementById("link-inline-error");
  const recentRow = document.getElementById("recent-chips-row");
  const lastEnteredSlot = document.getElementById("last-entered-slot");
  const loadingArea = document.getElementById("search-loading-area");
  const resultsArea = document.getElementById("search-results-area");
  const inspectorModal = document.getElementById("inspector-modal");
  const inspectorSheet = document.getElementById("inspector-sheet");
  const ambientBackdrop = document.getElementById("ambient-backdrop");
  const ambientImg = document.getElementById("ambient-backdrop-img");

  let currentResults = [];
  let activeFilter = "ALL";
  let lastEnteredVideo = null;
  let recentSearches = loadRecentSearches();
  let currentQuery = "";
  let continuationToken = null;
  let hasMoreResults = false;
  let isLoadingMore = false;
  let hasUserScrolled = false;
  const seenIds = new Set();

  function loadRecentSearches() {
    try {
      const raw = localStorage.getItem(RECENT_KEY);
      return raw ? JSON.parse(raw) : [];
    } catch {
      return [];
    }
  }

  function pushRecentSearch(q) {
    if (!q || isLikelyUrl(q)) return;
    recentSearches = [q, ...recentSearches.filter((item) => item !== q)].slice(0, 6);
    try {
      localStorage.setItem(RECENT_KEY, JSON.stringify(recentSearches));
    } catch {}
    renderRecentChips();
  }

  function setAmbientThumbnail(url) {
    if (url) {
      ambientImg.src = url;
      ambientBackdrop.classList.add("active");
    } else {
      ambientBackdrop.classList.remove("active");
    }
  }

  function renderRecentChips() {
    if (!recentSearches.length || currentResults.length > 0) {
      recentRow.innerHTML = "";
      return;
    }
    recentRow.innerHTML = recentSearches
      .map(
        (q) =>
          `<button type="button" class="glass-chip glass-bezel recent-chip" data-q="${escapeHtml(q)}">${escapeHtml(q)}</button>`
      )
      .join("");
    recentRow.querySelectorAll(".recent-chip").forEach((btn) => {
      btn.addEventListener("click", () => {
        inputEl.value = btn.dataset.q;
        clearBtn.classList.remove("hidden");
        handleSubmit(btn.dataset.q);
      });
    });
  }

  function renderLastEntered() {
    if (!lastEnteredVideo || currentResults.length > 0) {
      lastEnteredSlot.classList.add("hidden");
      lastEnteredSlot.innerHTML = "";
      return;
    }
    const v = lastEnteredVideo;
    lastEnteredSlot.classList.remove("hidden");
    lastEnteredSlot.innerHTML = `
      <div class="last-entered-card glass-bezel glass-sheen">
        <img class="last-entered-thumb" src="${escapeHtml(safeMediaUrl(v.thumbnail))}" alt="" />
        <div style="flex:1;min-width:0;">
          <div class="micro-label">Last Entered Video</div>
          <div style="font-size:13px;font-weight:600;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;">${escapeHtml(v.title)}</div>
          <div style="font-size:11px;color:var(--text-secondary);">${escapeHtml(v.channel)} · ${escapeHtml(v.duration_str || "Media")}</div>
        </div>
        <button id="reopen-last-btn" type="button" class="btn-pill">Inspect</button>
      </div>
    `;
    lastEnteredSlot.querySelector("#reopen-last-btn").addEventListener("click", () => {
      openSingleInspector(v);
    });
    refreshAllOpticalEffects(lastEnteredSlot);
  }

  function showInlineError(msg) {
    errorEl.textContent = msg;
    errorEl.classList.remove("hidden");
  }

  function clearInlineError() {
    errorEl.textContent = "";
    errorEl.classList.add("hidden");
  }

  function isLikelyUrl(text) {
    return /^https?:\/\//i.test(text.trim()) || /^(www\.)?(youtube\.com|youtu\.be)\//i.test(text.trim());
  }

  function renderSearchSkeleton(query) {
    loadingArea.classList.remove("hidden");
    resultsArea.classList.add("hidden");
    const cards = Array.from({ length: 6 })
      .map(
        () => `
      <div class="skeleton-card glass-bezel">
        <div class="skeleton-box" style="width:100%;aspect-ratio:16/9;"></div>
        <div class="skeleton-box" style="height:14px;width:86%;"></div>
        <div class="skeleton-box" style="height:12px;width:54%;"></div>
      </div>`
      )
      .join("");
    loadingArea.innerHTML = `
      <div class="search-loading-bar">
        <span class="radar-dot"></span>
        <span>${query ? `Searching YouTube for "${escapeHtml(query)}"...` : "Inspecting media metadata..."}</span>
      </div>
      <div class="media-grid">${cards}</div>
    `;
  }

  function normalizeUrlInput(text) {
    const t = text.trim();
    if (/^https?:\/\//i.test(t)) return t;
    return `https://${t}`;
  }

  async function handleSubmit(rawVal) {
    const val = (rawVal ?? inputEl.value).trim();
    clearInlineError();
    lastEnteredVideo = null;
    renderLastEntered();

    if (!val) return;

    if (isLikelyUrl(val)) {
      await handleUrlInspect(normalizeUrlInput(val));
    } else {
      await handleSearch(val);
    }
  }

  function setSearchBtnLoading(loading) {
    if (!submitBtn) return;
    submitBtn.disabled = loading;
    submitBtn.innerHTML = loading ? `<span class="spinner-ring dark"></span>` : "Go";
  }

  async function handleSearch(query) {
    heroEl.classList.add("has-results");
    recentRow.innerHTML = "";
    currentQuery = query;
    continuationToken = null;
    hasMoreResults = false;
    isLoadingMore = false;
    hasUserScrolled = false;
    seenIds.clear();
    setSearchBtnLoading(true);
    renderSearchSkeleton(query);

    try {
      const page = await api.searchYouTubePage(query, null, 0);
      loadingArea.classList.add("hidden");
      currentResults = (page?.results || []).filter((r) => {
        if (seenIds.has(r.id)) return false;
        seenIds.add(r.id);
        return true;
      });
      continuationToken = page?.continuation || null;
      hasMoreResults = Boolean(page?.has_more);
      activeFilter = "ALL";
      pushRecentSearch(query);

      if (currentResults.length > 0 && currentResults[0].thumbnail) {
        setAmbientThumbnail(currentResults[0].thumbnail);
      }
      renderSearchResults();
      if (viewLinkSection) viewLinkSection.scrollTop = 0;
    } catch (err) {
      loadingArea.classList.add("hidden");
      heroEl.classList.remove("has-results");
      showInlineError(String(err));
    } finally {
      setSearchBtnLoading(false);
    }
  }

  async function loadMoreResults() {
    if (!currentQuery || !hasMoreResults || isLoadingMore) return;
    isLoadingMore = true;

    const moreLoader = resultsArea.querySelector("#search-more-loader");
    if (moreLoader) {
      moreLoader.classList.remove("hidden");
    }

    try {
      const page = await api.searchYouTubePage(
        currentQuery,
        continuationToken,
        currentResults.length
      );
      const fresh = (page?.results || []).filter((r) => {
        if (seenIds.has(r.id)) return false;
        seenIds.add(r.id);
        return true;
      });
      continuationToken = page?.continuation || null;
      hasMoreResults = Boolean(page?.has_more) && (fresh.length > 0 || continuationToken !== null);

      if (fresh.length > 0) {
        currentResults.push(...fresh);
        const matchingFresh = filterItems(fresh);
        const grid = resultsArea.querySelector(".media-grid");
        if (grid && matchingFresh.length > 0) {
          const fragmentHtml = matchingFresh.map((item) => buildCardHtml(item)).join("");
          grid.insertAdjacentHTML("beforeend", fragmentHtml);
          bindCardTriggers(grid);
          refreshAllOpticalEffects(grid);
        }
      }
    } catch {
      hasMoreResults = false;
    } finally {
      isLoadingMore = false;
      if (moreLoader) {
        moreLoader.classList.add("hidden");
      }
    }
  }

  async function handleUrlInspect(url, sourceCardEl = null) {
    let launchOrigin = null;
    let cardDlBtn = null;
    let origBtnHtml = null;

    setSearchBtnLoading(true);
    if (sourceCardEl) {
      sourceCardEl.classList.add("is-selecting");
      cardDlBtn = sourceCardEl.querySelector(".open-details-dl-btn");
      if (cardDlBtn) {
        origBtnHtml = cardDlBtn.innerHTML;
        cardDlBtn.disabled = true;
        cardDlBtn.innerHTML = `<span class="spinner-ring"></span><span>Loading...</span>`;
      }
      loadingArea.classList.remove("hidden");
      loadingArea.innerHTML = `
        <div class="search-loading-bar">
          <span class="spinner-ring"></span>
          <span>Fetching video formats &amp; audio tracks...</span>
        </div>
      `;
      const rect = sourceCardEl.getBoundingClientRect();
      const vpCx = window.innerWidth / 2;
      const vpCy = window.innerHeight / 2;
      const cardCx = rect.left + rect.width / 2;
      const cardCy = rect.top + rect.height / 2;
      launchOrigin = {
        dx: `${Math.round(cardCx - vpCx)}px`,
        dy: `${Math.round(cardCy - vpCy)}px`,
        scale: Math.max(0.35, Math.min(0.88, rect.width / 760)).toFixed(3),
      };
    } else {
      renderSearchSkeleton(null);
      resultsArea.classList.add("hidden");
    }

    try {
      const resp = await api.inspectMedia(url);
      if (sourceCardEl) sourceCardEl.classList.remove("is-selecting");
      loadingArea.classList.add("hidden");
      if (resp.kind === "SingleVideo") {
        lastEnteredVideo = resp;
        setAmbientThumbnail(resp.thumbnail);
        renderLastEntered();
        openSingleInspector(resp, null, launchOrigin);
      } else if (resp.kind === "Playlist") {
        setAmbientThumbnail(resp.thumbnail);
        openPlaylistInspector(resp, launchOrigin);
      }
    } catch (err) {
      if (sourceCardEl) sourceCardEl.classList.remove("is-selecting");
      loadingArea.classList.add("hidden");
      const msg = String(err);
      if (msg.includes("BOT_GATE:") && onBotGate) {
        onBotGate(msg.replace(/^BOT_GATE:\s*/, ""), () => handleUrlInspect(url, sourceCardEl));
      } else {
        showInlineError(msg);
      }
    } finally {
      setSearchBtnLoading(false);
      if (cardDlBtn && origBtnHtml !== null) {
        cardDlBtn.disabled = false;
        cardDlBtn.innerHTML = origBtnHtml;
      }
    }
  }

  function filterItems(list) {
    if (activeFilter === "ALL") return list;
    if (activeFilter === "LIVE") return list.filter((r) => r.is_live);
    if (activeFilter === "SHORTS") return list.filter((r) => r.is_short);
    return list.filter((r) => !r.is_live && !r.is_short);
  }

  function getFilteredResults() {
    return filterItems(currentResults);
  }

  function buildCardHtml(item) {
    return `
      <article class="media-card glass-bezel glass-sheen" data-id="${escapeHtml(item.id)}">
        <div class="media-thumb-wrap is-clickable card-inspect-trigger" data-url="${escapeHtml(item.url)}">
          <img class="media-thumb" loading="lazy" src="${escapeHtml(safeMediaUrl(item.thumbnail))}" alt="" />
          <button
            type="button"
            class="thumb-grab-btn"
            data-url="${escapeHtml(item.url)}"
            data-title="${escapeHtml(item.title)}"
            data-thumb="${escapeHtml(item.thumbnail)}"
            title="Grab Thumbnail Only"
          >
            <svg viewBox="0 0 24 24"><rect x="3" y="4" width="18" height="16" rx="3"/><circle cx="8.5" cy="9.5" r="1.5"/><path d="m21 15-5-5L5 20"/></svg>
          </button>
          <span class="duration-pill">
            ${item.is_live ? `<span class="live-dot"></span>` : ""}
            ${escapeHtml(item.duration_str || "VIDEO")}
          </span>
        </div>
        <div class="media-card-body">
          <div class="media-title">${escapeHtml(item.title)}</div>
          <div class="media-meta">
            <span>${escapeHtml(item.channel)}</span>
            ${item.view_count ? `<span>· ${escapeHtml(item.view_count)}</span>` : ""}
          </div>
          <div class="media-card-actions" style="justify-content:flex-end;">
            <button type="button" class="btn-pill open-details-dl-btn" data-url="${escapeHtml(item.url)}" title="Download & Options">
              <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M12 4v12"/><path d="m7 11 5 5 5-5"/><path d="M5 20h14"/></svg>
              <span>Download</span>
            </button>
          </div>
        </div>
      </article>
    `;
  }

  function bindCardTriggers(container) {
    container.querySelectorAll(".open-details-dl-btn, .card-inspect-trigger").forEach((el) => {
      if (el.dataset.boundInspect === "1") return;
      el.dataset.boundInspect = "1";
      el.addEventListener("click", () => {
        const card = el.closest(".media-card");
        handleUrlInspect(el.dataset.url, card);
      });
    });

    container.querySelectorAll(".thumb-grab-btn").forEach((btn) => {
      if (btn.dataset.boundThumb === "1") return;
      btn.dataset.boundThumb = "1";
      btn.addEventListener("click", async (e) => {
        e.stopPropagation();
        const origHtml = btn.innerHTML;
        btn.disabled = true;
        btn.innerHTML = `<span class="spinner-ring"></span>`;
        try {
          const savedPath = await api.downloadThumbnailOnly(
            btn.dataset.url,
            btn.dataset.title,
            btn.dataset.thumb
          );
          onNotifySuccess?.(btn.dataset.title, "JPG", savedPath, "Thumbnail Saved");
        } catch (err) {
          showInlineError(String(err));
        } finally {
          btn.disabled = false;
          btn.innerHTML = origHtml;
        }
      });
    });
  }

  function renderSearchResults() {
    resultsArea.classList.remove("hidden");
    const filtered = getFilteredResults();

    const chips = ["ALL", "VIDEOS", "LIVE", "SHORTS"]
      .map(
        (tag) =>
          `<button type="button" class="glass-chip glass-bezel cylindrical-item ${
            activeFilter === tag ? "active" : ""
          }" data-filter="${tag}">${tag}</button>`
      )
      .join("");

    const cardsHtml = filtered.length
      ? filtered.map((item) => buildCardHtml(item)).join("")
      : `<div class="empty-state">No results match the "${activeFilter}" filter.</div>`;

    const dotCount = Math.max(1, Math.min(5, Math.ceil(filtered.length / 4)));
    const dotsHtml = Array.from({ length: dotCount })
      .map((_, i) => `<span class="carousel-dot ${i === 0 ? "active" : ""}"></span>`)
      .join("");

    resultsArea.innerHTML = `
      <div class="filter-bar-row">
        <div class="cylindrical-strip" style="flex:1;">${chips}</div>
        <button id="clear-search-results" type="button" class="btn-pill">Clear</button>
      </div>
      <div class="carousel-dots">${dotsHtml}</div>
      <div class="media-grid">${cardsHtml}</div>
      <div id="search-more-loader" class="search-loading-bar hidden" style="justify-content:center;padding-bottom:28px;">
        <span class="spinner-ring"></span>
        <span>Loading more videos...</span>
      </div>
    `;

    resultsArea.querySelectorAll("[data-filter]").forEach((btn) => {
      btn.addEventListener("click", async () => {
        activeFilter = btn.dataset.filter;
        renderSearchResults();
        if (activeFilter === "SHORTS" && getFilteredResults().length === 0 && currentQuery) {
          const moreLoader = resultsArea.querySelector("#search-more-loader");
          if (moreLoader) moreLoader.classList.remove("hidden");
          try {
            const shortsPage = await api.searchYouTubePage(`${currentQuery} #shorts`, null, 0);
            const foundShorts = (shortsPage?.results || []).filter((r) => {
              if (!r.is_short && !String(r.url).includes("/shorts/")) {
                if (r.duration_sec && r.duration_sec <= 65) {
                  r.is_short = true;
                }
              }
              if (seenIds.has(r.id)) return false;
              seenIds.add(r.id);
              return true;
            });
            if (foundShorts.length > 0) {
              currentResults.push(...foundShorts);
              renderSearchResults();
            }
          } catch {}
          const afterLoader = resultsArea.querySelector("#search-more-loader");
          if (afterLoader) afterLoader.classList.add("hidden");
        }
      });
    });

    resultsArea.querySelector("#clear-search-results").addEventListener("click", () => {
      currentResults = [];
      currentQuery = "";
      continuationToken = null;
      hasMoreResults = false;
      hasUserScrolled = false;
      seenIds.clear();
      resultsArea.classList.add("hidden");
      heroEl.classList.remove("has-results");
      setAmbientThumbnail(null);
      renderRecentChips();
    });

    bindCardTriggers(resultsArea);
    refreshAllOpticalEffects(resultsArea);
  }

  function applyLaunchOrigin(launchOrigin) {
    inspectorModal.classList.remove("is-card-launch", "is-link-launch");
    if (launchOrigin) {
      inspectorModal.style.setProperty("--launch-dx", launchOrigin.dx);
      inspectorModal.style.setProperty("--launch-dy", launchOrigin.dy);
      inspectorModal.style.setProperty("--launch-scale", launchOrigin.scale);
      inspectorModal.classList.add("is-card-launch");
    } else {
      inspectorModal.style.removeProperty("--launch-dx");
      inspectorModal.style.removeProperty("--launch-dy");
      inspectorModal.style.removeProperty("--launch-scale");
      inspectorModal.classList.add("is-link-launch");
    }
  }

  function closeInspector() {
    inspectorModal.classList.add("hidden");
    inspectorModal.classList.remove("is-card-launch", "is-link-launch");
    inspectorSheet.innerHTML = "";
  }

  function openSingleInspector(info, onOverrideSave = null, launchOrigin = null) {
    const settings = getSettings();
    const videoFormats = info.formats.filter((f) => f.has_video);
    const audioFormats = info.formats.filter((f) => !f.has_video && f.has_audio);

    const defaultAudioTrack =
      info.audio_tracks?.find((t) => t.is_original) || info.audio_tracks?.[0] || null;

    let mode = "video_audio";
    let selectedFormat = videoFormats[0] || info.formats[0] || null;
    let container = settings.default_video_container || "mp4";
    let selectedAudioIds = defaultAudioTrack ? [defaultAudioTrack.format_id] : [];
    let subtitleMode = settings.default_subtitle_lang !== "none" ? "selected" : "none";
    let subtitleLangs = settings.default_subtitle_lang !== "none" ? [settings.default_subtitle_lang] : [];
    let drawerOpen = false;
    let customCmdOpen = false;
    let editableTitle = info.title || "video";
    let optRecode = false;
    let optThumb = false;
    let optMp3 = false;
    let optSponsorblock = false;
    let optSkipIntro = false;
    let optSplitChapters = false;
    let clipStart = "";
    let clipEnd = "";
    let customArgsText = "";

    const render = () => {
      const activeList = mode === "audio_only" ? audioFormats : videoFormats;
      if (!selectedFormat || (mode === "audio_only" && selectedFormat.has_video) || (mode === "video_audio" && !selectedFormat.has_video)) {
        selectedFormat = activeList[0] || null;
      }

      const multiAudioActive = mode === "video_audio" && selectedAudioIds.length > 1;
      const effectiveContainer = mode === "audio_only"
        ? (["mp3", "m4a", "opus"].includes(container) ? container : (settings.default_audio_format || "mp3"))
        : multiAudioActive
          ? "mkv"
          : (["mp4", "mkv", "webm"].includes(container) ? container : (settings.default_video_container || "mp4"));

      const formatCards = activeList
        .slice(0, 24)
        .map((f) => {
          const active = selectedFormat && selectedFormat.format_id === f.format_id;
          const sizeTxt = formatBytes(f.filesize, f.is_estimated);
          const sub = mode === "audio_only"
            ? `${f.acodec} · ${f.ext.toUpperCase()}`
            : `${f.vcodec}${f.fps ? ` ${Math.round(f.fps)}fps` : ""} · ${f.ext.toUpperCase()}`;
          return `
            <button type="button" class="format-option-card cylindrical-item ${active ? "active" : ""}" data-fid="${escapeHtml(f.format_id)}">
              <strong style="font-size:13px;">${escapeHtml(f.resolution)}</strong>
              <span style="font-size:11px;color:var(--text-secondary);">${escapeHtml(sub)}</span>
              <span style="font-size:10.5px;color:var(--text-muted);">${escapeHtml(sizeTxt)}</span>
            </button>
          `;
        })
        .join("");

      const audioTracksHtml = info.audio_tracks.length
        ? `
          <div class="setting-row">
            <span class="micro-label">Audio Tracks (${selectedAudioIds.length} selected — click to select multiple)</span>
            <div class="cylindrical-strip">
              ${info.audio_tracks
                .map((t) => {
                  const checked = selectedAudioIds.includes(t.format_id);
                  const origTag = t.is_original ? " · Original" : "";
                  return `<button type="button" class="glass-chip cylindrical-item audio-track-chip ${checked ? "active" : ""}" data-aid="${escapeHtml(t.format_id)}">${escapeHtml(t.label)} (${escapeHtml(t.acodec)}${origTag})</button>`;
                })
                .join("")}
            </div>
            ${multiAudioActive ? `<div class="glass-chip" style="width:fit-content;">Container switched to .MKV to preserve multiple audio tracks.</div>` : ""}
          </div>
        `
        : "";

      const subList = info.subtitles?.length
        ? info.subtitles
        : [{ lang: "en", name: "English", is_auto: false }];

      const subtitlesHtml = `
        <div class="setting-row">
          <div style="display:flex;align-items:center;justify-content:space-between;gap:8px;flex-wrap:wrap;">
            <span class="micro-label">Subtitles Embedding (${
              subtitleMode === "all"
                ? "All languages"
                : subtitleMode === "selected"
                  ? `${subtitleLangs.length} selected`
                  : "None"
            })</span>
            <div style="display:flex;align-items:center;gap:8px;">
              <button id="insp-extract-subs-btn" type="button" class="glass-chip" title="Download subtitles only without video">Extract Subtitles Only</button>
              <div class="segmented-pill" style="padding:2px;">
                <button type="button" class="switch-btn sub-mode-btn ${subtitleMode === "none" ? "active" : ""}" data-sub-mode="none" style="padding:4px 10px;font-size:10px;">None</button>
                <button type="button" class="switch-btn sub-mode-btn ${subtitleMode === "all" ? "active" : ""}" data-sub-mode="all" style="padding:4px 10px;font-size:10px;">Embed All</button>
              </div>
            </div>
          </div>
          <div class="cylindrical-strip">
            ${subList
              .map((s) => {
                const active = subtitleMode === "selected" && subtitleLangs.includes(s.lang);
                return `<button type="button" class="glass-chip cylindrical-item sub-lang-chip ${active ? "active" : ""}" data-lang="${escapeHtml(s.lang)}">${escapeHtml(s.name)} (${escapeHtml(s.lang)})</button>`;
              })
              .join("")}
          </div>
        </div>
      `;

      inspectorSheet.innerHTML = `
        <div class="inspector-mini-header">
          <div style="display:flex;flex-direction:column;gap:4px;min-width:0;flex:1;">
            <span class="micro-label">${info.is_live ? "Livestream Inspector" : "Media Inspector"}</span>
            <div style="display:flex;align-items:center;gap:8px;flex-wrap:wrap;">
              <span class="glass-chip" style="padding:3px 10px;font-size:10.5px;">${escapeHtml(info.channel)}</span>
              <span class="glass-chip" style="padding:3px 10px;font-size:10.5px;">
                ${info.is_live ? `<span class="live-dot" style="display:inline-block;margin-right:4px;"></span>` : ""}
                ${escapeHtml(info.duration_str || "LIVE")}
              </span>
              <button id="insp-grab-thumb-btn" type="button" class="glass-chip" style="padding:3px 10px;font-size:10.5px;" title="Grab Thumbnail Only">Grab Thumbnail</button>
            </div>
          </div>
          <div class="inspector-mini-right">
            <img class="inspector-mini-thumb" src="${escapeHtml(safeMediaUrl(info.thumbnail))}" alt="" />
            <button id="insp-close-btn" type="button" class="btn-circle" title="Close">
              <svg viewBox="0 0 24 24"><path d="M18 6 6 18M6 6l12 12"/></svg>
            </button>
          </div>
        </div>

        <div class="setting-row">
          <span class="micro-label">Output Filename</span>
          <input id="insp-title-input" class="glass-input" type="text" value="${escapeHtml(editableTitle)}" />
          <span id="insp-sanitize-hint" class="hidden" style="font-size:11px;color:var(--text-secondary);"></span>
        </div>

        <div style="display:flex;flex-wrap:wrap;align-items:center;justify-content:space-between;gap:12px;">
          <div class="segmented-pill">
            <button type="button" class="switch-btn ${mode === "video_audio" ? "active" : ""}" data-mode="video_audio">Video + Audio</button>
            <button type="button" class="switch-btn ${mode === "audio_only" ? "active" : ""}" data-mode="audio_only">Audio Only</button>
          </div>

          <div style="display:flex;align-items:center;gap:8px;">
            <select id="insp-container-select" class="glass-select" style="width:110px;" ${multiAudioActive ? "disabled" : ""}>
              ${
                mode === "audio_only"
                  ? ["mp3", "m4a", "opus"]
                      .map((c) => `<option value="${c}" ${effectiveContainer === c ? "selected" : ""}>${c.toUpperCase()}</option>`)
                      .join("")
                  : ["mp4", "mkv", "webm"]
                      .map((c) => `<option value="${c}" ${effectiveContainer === c ? "selected" : ""}>${c.toUpperCase()}</option>`)
                      .join("")
              }
            </select>
          </div>
        </div>

        <div class="glass-panel" style="padding:12px 14px;gap:10px;">
          <div style="display:flex;flex-wrap:wrap;align-items:center;justify-content:space-between;gap:8px;">
            <div style="display:flex;flex-wrap:wrap;gap:6px;">
              <span class="glass-chip">${escapeHtml(selectedFormat?.resolution || "Best")}</span>
              <span class="glass-chip">${escapeHtml(effectiveContainer.toUpperCase())}</span>
              <span class="glass-chip">${escapeHtml(mode === "audio_only" ? (selectedFormat?.acodec || "Audio") : (selectedFormat?.vcodec || "H.264"))}</span>
              <span class="glass-chip">${escapeHtml(formatBytes(selectedFormat?.filesize, selectedFormat?.is_estimated))}</span>
            </div>
            <button id="toggle-formats-btn" type="button" class="btn-pill">${drawerOpen ? "Hide Formats ▴" : "Change Format ▾"}</button>
          </div>

          <div class="formats-drawer ${drawerOpen ? "open" : ""}">
            <div class="cylindrical-strip" style="padding-top:8px;">${formatCards || '<span style="color:var(--text-muted);font-size:12px;">Default best stream selected</span>'}</div>
          </div>
        </div>

        ${audioTracksHtml}

        ${subtitlesHtml}

        <div class="setting-row ${info.is_live || mode === "audio_only" ? "hidden" : ""}">
          <span class="micro-label">Clip Trimming (Optional)</span>
          <div style="display:grid;grid-template-columns:1fr 1fr;gap:10px;">
            <input id="insp-clip-start" class="glass-input" type="text" value="${escapeHtml(clipStart)}" placeholder="Start (e.g. 00:15)" />
            <input id="insp-clip-end" class="glass-input" type="text" value="${escapeHtml(clipEnd)}" placeholder="End (e.g. 01:45)" />
          </div>
        </div>

        <div style="display:flex;flex-direction:column;gap:8px;">
          <label class="checkbox-row">
            <input id="opt-recode" type="checkbox" ${optRecode ? "checked" : ""} />
            <span>Recode to most compatible codec (H.264 / AAC Hardware Accelerated)</span>
          </label>
          <label class="checkbox-row">
            <input id="opt-thumb" type="checkbox" ${optThumb ? "checked" : ""} />
            <span>Download thumbnail along with video</span>
          </label>
          <label class="checkbox-row ${mode === "audio_only" ? "hidden" : ""}">
            <input id="opt-mp3" type="checkbox" ${optMp3 ? "checked" : ""} />
            <span>Download separate audio track (MP3)</span>
          </label>
          <label class="checkbox-row">
            <input id="opt-sponsorblock" type="checkbox" ${optSponsorblock ? "checked" : ""} />
            <span>SponsorBlock (Remove Sponsor &amp; Self-Promo Segments)</span>
          </label>
          <label class="checkbox-row">
            <input id="opt-skip-intro" type="checkbox" ${optSkipIntro ? "checked" : ""} />
            <span>Skip Intro &amp; Outro</span>
          </label>
          <label class="checkbox-row ${mode === "audio_only" ? "hidden" : ""}">
            <input id="opt-split-chapters" type="checkbox" ${optSplitChapters ? "checked" : ""} />
            <span>Split Video by Chapters</span>
          </label>
        </div>

        <div>
          <button id="toggle-custom-cmd" type="button" class="glass-chip">Custom yt-dlp Flags ${customCmdOpen ? "▴" : "▾"}</button>
          <div id="custom-cmd-wrap" class="${customCmdOpen ? "" : "hidden"}" style="margin-top:8px;">
            <input id="insp-custom-args" class="glass-input" type="text" value="${escapeHtml(customArgsText)}" placeholder="e.g. --limit-rate 10M" />
          </div>
        </div>

        <div style="display:flex;justify-content:space-between;align-items:center;gap:10px;padding-top:4px;flex-wrap:wrap;">
          <span style="font-size:11px;color:var(--text-muted);">Title, description &amp; source link metadata embedded automatically</span>
          <div style="display:flex;gap:10px;">
            <button id="insp-cancel-btn" type="button" class="btn-pill">Cancel</button>
            <button id="insp-start-btn" type="button" class="btn-pill primary">${onOverrideSave ? "Save Item Settings" : "Start Download"}</button>
          </div>
        </div>
      `;

      const titleInput = inspectorSheet.querySelector("#insp-title-input");
      const sanitizeHint = inspectorSheet.querySelector("#insp-sanitize-hint");
      titleInput.addEventListener("input", () => {
        editableTitle = titleInput.value;
        const res = sanitizeWinTitle(titleInput.value);
        if (res.modified) {
          sanitizeHint.textContent = `Windows safe filename: ${res.value}`;
          sanitizeHint.classList.remove("hidden");
        } else {
          sanitizeHint.classList.add("hidden");
        }
      });

      inspectorSheet.querySelector("#insp-clip-start")?.addEventListener("input", (e) => {
        clipStart = e.target.value;
      });
      inspectorSheet.querySelector("#insp-clip-end")?.addEventListener("input", (e) => {
        clipEnd = e.target.value;
      });
      inspectorSheet.querySelector("#insp-custom-args")?.addEventListener("input", (e) => {
        customArgsText = e.target.value;
      });
      inspectorSheet.querySelector("#opt-recode")?.addEventListener("change", (e) => {
        optRecode = e.target.checked;
      });
      inspectorSheet.querySelector("#opt-thumb")?.addEventListener("change", (e) => {
        optThumb = e.target.checked;
      });
      inspectorSheet.querySelector("#opt-mp3")?.addEventListener("change", (e) => {
        optMp3 = e.target.checked;
      });
      inspectorSheet.querySelector("#opt-sponsorblock")?.addEventListener("change", (e) => {
        optSponsorblock = e.target.checked;
      });
      inspectorSheet.querySelector("#opt-skip-intro")?.addEventListener("change", (e) => {
        optSkipIntro = e.target.checked;
      });
      inspectorSheet.querySelector("#opt-split-chapters")?.addEventListener("change", (e) => {
        optSplitChapters = e.target.checked;
      });

      inspectorSheet.querySelector("#insp-grab-thumb-btn")?.addEventListener("click", async (e) => {
        const btn = e.currentTarget;
        const orig = btn.innerHTML;
        btn.disabled = true;
        btn.innerHTML = `<span class="spinner-ring"></span><span>Saving...</span>`;
        try {
          const safeTitle = sanitizeWinTitle(editableTitle).value;
          const savedPath = await api.downloadThumbnailOnly(info.url, safeTitle, info.thumbnail);
          onNotifySuccess?.(safeTitle, "JPG", savedPath, "Thumbnail Saved");
        } catch (err) {
          alert(String(err));
        } finally {
          btn.disabled = false;
          btn.innerHTML = orig;
        }
      });

      inspectorSheet.querySelector("#insp-extract-subs-btn")?.addEventListener("click", async (e) => {
        const btn = e.currentTarget;
        const orig = btn.textContent;
        btn.disabled = true;
        btn.textContent = "Extracting...";
        try {
          const safeTitle = sanitizeWinTitle(editableTitle).value;
          const modeToSend = subtitleMode === "none" ? "selected" : subtitleMode;
          const langsToSend =
            modeToSend === "selected" && !subtitleLangs.length ? ["en"] : subtitleLangs;
          const savedPath = await api.downloadSubtitlesOnly(
            info.url,
            safeTitle,
            modeToSend,
            langsToSend
          );
          onNotifySuccess?.(safeTitle, "SUBS", savedPath, "Subtitles Extracted");
        } catch (err) {
          alert(String(err));
        } finally {
          btn.disabled = false;
          btn.textContent = orig;
        }
      });

      inspectorSheet.querySelector("#insp-close-btn").addEventListener("click", closeInspector);
      inspectorSheet.querySelector("#insp-cancel-btn").addEventListener("click", closeInspector);

      inspectorSheet.querySelectorAll("[data-mode]").forEach((btn) => {
        btn.addEventListener("click", () => {
          mode = btn.dataset.mode;
          container = mode === "audio_only" ? (settings.default_audio_format || "mp3") : (settings.default_video_container || "mp4");
          render();
        });
      });

      inspectorSheet.querySelector("#insp-container-select").addEventListener("change", (e) => {
        container = e.target.value;
        render();
      });

      inspectorSheet.querySelector("#toggle-formats-btn").addEventListener("click", () => {
        drawerOpen = !drawerOpen;
        render();
      });

      inspectorSheet.querySelectorAll("[data-fid]").forEach((card) => {
        card.addEventListener("click", () => {
          selectedFormat = activeList.find((f) => f.format_id === card.dataset.fid) || selectedFormat;
          render();
        });
      });

      inspectorSheet.querySelectorAll(".audio-track-chip").forEach((chip) => {
        chip.addEventListener("click", () => {
          const aid = chip.dataset.aid;
          if (selectedAudioIds.includes(aid)) {
            selectedAudioIds = selectedAudioIds.filter((x) => x !== aid);
          } else {
            selectedAudioIds = [...selectedAudioIds, aid];
          }
          render();
        });
      });

      inspectorSheet.querySelectorAll(".sub-mode-btn").forEach((btn) => {
        btn.addEventListener("click", () => {
          const m = btn.dataset.subMode;
          subtitleMode = m;
          if (m !== "selected") {
            subtitleLangs = [];
          }
          render();
        });
      });

      inspectorSheet.querySelectorAll(".sub-lang-chip").forEach((chip) => {
        chip.addEventListener("click", () => {
          const lang = chip.dataset.lang;
          if (subtitleMode !== "selected") {
            subtitleMode = "selected";
            subtitleLangs = [lang];
          } else if (subtitleLangs.includes(lang)) {
            subtitleLangs = subtitleLangs.filter((l) => l !== lang);
            if (!subtitleLangs.length) subtitleMode = "none";
          } else {
            subtitleLangs = [...subtitleLangs, lang];
          }
          render();
        });
      });

      inspectorSheet.querySelector("#toggle-custom-cmd").addEventListener("click", () => {
        customCmdOpen = !customCmdOpen;
        inspectorSheet.querySelector("#custom-cmd-wrap").classList.toggle("hidden", !customCmdOpen);
      });

      inspectorSheet.querySelector("#insp-start-btn").addEventListener("click", async () => {
        const chosenAudio = info.audio_tracks?.find((t) => selectedAudioIds.includes(t.format_id));
        const sendAudioIds =
          mode === "video_audio" &&
          selectedFormat?.has_audio &&
          selectedAudioIds.length <= 1 &&
          (!chosenAudio || chosenAudio.is_original)
            ? []
            : selectedAudioIds;
        const resolvedAudioCodec =
          mode === "audio_only"
            ? selectedFormat?.acodec || "AAC"
            : sendAudioIds.length > 0 && chosenAudio
              ? chosenAudio.acodec
              : selectedFormat?.has_audio
                ? selectedFormat.acodec
                : chosenAudio?.acodec || "none";

        const req = {
          url: info.url,
          title: sanitizeWinTitle(editableTitle).value,
          thumbnail: info.thumbnail,
          channel: info.channel,
          duration_str: info.duration_str,
          mode,
          format_id: selectedFormat?.format_id || null,
          container: effectiveContainer,
          video_codec: selectedFormat?.vcodec || "H.264",
          audio_codec: resolvedAudioCodec,
          quality_label: selectedFormat?.resolution || "Best",
          audio_track_ids: sendAudioIds,
          subtitle_mode: subtitleMode,
          subtitle_langs: subtitleLangs,
          recode_compatible: optRecode,
          download_thumbnail: optThumb,
          download_separate_mp3: optMp3,
          sponsorblock_remove: optSponsorblock,
          skip_intro: optSkipIntro,
          split_chapters: optSplitChapters,
          clip_start: clipStart.trim() || null,
          clip_end: clipEnd.trim() || null,
          custom_args: customArgsText,
          is_live: info.is_live,
          allow_metered: false,
          playlist_title: null,
        };

        if (onOverrideSave) {
          onOverrideSave(req);
          closeInspector();
          return;
        }
        closeInspector();
        const started = await onStartDownload(req);
        if (started) onNavigateDownloads();
      });

      refreshAllOpticalEffects(inspectorSheet);
    };

    applyLaunchOrigin(launchOrigin);
    inspectorModal.classList.remove("hidden");
    render();
  }

  function openPlaylistInspector(playlist, launchOrigin = null) {
    const settings = getSettings();
    let commonContainer = settings.default_video_container || "mp4";
    let commonSub = "none";
    let commonRecode = false;
    let bestQualityAll = true;
    const selectedIds = new Set(playlist.entries.map((e) => e.id));
    const overrides = new Map();

    const render = () => {
      const rows = playlist.entries
        .map(
          (entry) => `
          <div class="playlist-row">
            <input type="checkbox" class="pl-check" data-id="${escapeHtml(entry.id)}" ${selectedIds.has(entry.id) ? "checked" : ""} />
            <img src="${escapeHtml(safeMediaUrl(entry.thumbnail))}" alt="" style="width:72px;height:40px;border-radius:8px;object-fit:cover;flex-shrink:0;" />
            <div style="flex:1;min-width:0;">
              <div style="font-size:12.5px;font-weight:600;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;">${entry.index}. ${escapeHtml(entry.title)}</div>
              <div style="font-size:11px;color:var(--text-secondary);">${escapeHtml(entry.duration_str || "VIDEO")}${overrides.has(entry.id) ? " · Custom Override" : ""}</div>
            </div>
            <button type="button" class="btn-pill pl-config-btn" data-url="${escapeHtml(entry.url)}" data-id="${escapeHtml(entry.id)}">Configure</button>
          </div>
        `
        )
        .join("");

      inspectorSheet.innerHTML = `
        <div style="display:flex;align-items:center;justify-content:space-between;">
          <span class="micro-label">Playlist Inspector</span>
          <button id="pl-close-btn" type="button" class="btn-circle">
            <svg viewBox="0 0 24 24"><path d="M18 6 6 18M6 6l12 12"/></svg>
          </button>
        </div>

        <div style="display:flex;align-items:center;gap:14px;">
          <img src="${escapeHtml(safeMediaUrl(playlist.thumbnail))}" alt="" style="width:108px;height:62px;border-radius:12px;object-fit:cover;" />
          <div style="min-width:0;flex:1;">
            <h2 class="editorial-title" style="font-size:28px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;">${escapeHtml(playlist.title)}</h2>
            <div style="display:flex;gap:8px;margin-top:4px;">
              <span class="glass-chip">${playlist.entry_count} videos</span>
              <span class="glass-chip">${escapeHtml(playlist.channel)}</span>
            </div>
          </div>
        </div>

        <div class="glass-panel" style="padding:12px 14px;gap:10px;">
          <span class="micro-label">Common Settings</span>
          <div style="display:flex;flex-wrap:wrap;align-items:center;gap:10px;">
            <select id="pl-container" class="glass-select" style="width:110px;">
              ${["mp4", "mkv", "webm"].map((c) => `<option value="${c}" ${commonContainer === c ? "selected" : ""}>${c.toUpperCase()}</option>`).join("")}
            </select>
            <select id="pl-sub" class="glass-select" style="width:140px;">
              <option value="none" ${commonSub === "none" ? "selected" : ""}>No Subtitles</option>
              <option value="en" ${commonSub === "en" ? "selected" : ""}>English Subs</option>
              <option value="all" ${commonSub === "all" ? "selected" : ""}>Embed All Subs</option>
            </select>
            <label class="checkbox-row">
              <input id="pl-recode" type="checkbox" ${commonRecode ? "checked" : ""} />
              <span>Recode H.264/AAC</span>
            </label>
            <button id="pl-best-btn" type="button" class="btn-pill ${bestQualityAll ? "primary" : ""}">Set Best Quality for All</button>
          </div>
        </div>

        <div class="playlist-list">${rows}</div>

        <div style="display:flex;justify-content:space-between;align-items:center;">
          <span class="micro-label">${selectedIds.size} selected</span>
          <div style="display:flex;gap:10px;">
            <button id="pl-cancel-btn" type="button" class="btn-pill">Cancel</button>
            <button id="pl-start-btn" type="button" class="btn-pill primary">Download Selected (${selectedIds.size})</button>
          </div>
        </div>
      `;

      inspectorSheet.querySelector("#pl-close-btn").addEventListener("click", closeInspector);
      inspectorSheet.querySelector("#pl-cancel-btn").addEventListener("click", closeInspector);
      inspectorSheet.querySelector("#pl-container").addEventListener("change", (e) => {
        commonContainer = e.target.value;
      });
      inspectorSheet.querySelector("#pl-sub").addEventListener("change", (e) => {
        commonSub = e.target.value;
      });
      inspectorSheet.querySelector("#pl-recode").addEventListener("change", (e) => {
        commonRecode = e.target.checked;
      });
      inspectorSheet.querySelector("#pl-best-btn").addEventListener("click", () => {
        bestQualityAll = true;
        overrides.clear();
        render();
      });

      inspectorSheet.querySelectorAll(".pl-check").forEach((chk) => {
        chk.addEventListener("change", () => {
          if (chk.checked) selectedIds.add(chk.dataset.id);
          else selectedIds.delete(chk.dataset.id);
          render();
        });
      });

      inspectorSheet.querySelectorAll(".pl-config-btn").forEach((btn) => {
        btn.addEventListener("click", async () => {
          btn.textContent = "Loading...";
          try {
            const resp = await api.inspectMedia(btn.dataset.url);
            if (resp.kind === "SingleVideo") {
              openSingleInspector(resp, (customReq) => {
                customReq.playlist_title = playlist.title;
                overrides.set(btn.dataset.id, customReq);
                openPlaylistInspector(playlist);
              });
            }
          } catch (err) {
            btn.textContent = "Error";
          }
        });
      });

      inspectorSheet.querySelector("#pl-start-btn").addEventListener("click", async () => {
        const reqs = playlist.entries
          .filter((e) => selectedIds.has(e.id))
          .map((e) => {
            if (overrides.has(e.id)) return overrides.get(e.id);
            return {
              url: e.url,
              title: e.title,
              thumbnail: e.thumbnail,
              channel: e.channel,
              duration_str: e.duration_str,
              mode: "video_audio",
              format_id: null,
              container: commonContainer,
              video_codec: "Best",
              audio_codec: "AAC",
              audio_track_ids: [],
              subtitle_mode: commonSub === "all" ? "all" : commonSub === "en" ? "selected" : "none",
              subtitle_langs: commonSub === "en" ? ["en"] : [],
              recode_compatible: commonRecode,
              download_thumbnail: false,
              download_separate_mp3: false,
              custom_args: "",
              is_live: e.is_live,
              allow_metered: false,
              playlist_title: playlist.title,
            };
          });
        if (!reqs.length) return;
        closeInspector();
        await onStartBatch(reqs);
        onNavigateDownloads();
      });
    };

    applyLaunchOrigin(launchOrigin);
    inspectorModal.classList.remove("hidden");
    render();
  }

  formEl.addEventListener("submit", (e) => {
    e.preventDefault();
    handleSubmit();
  });

  inputEl.addEventListener("input", () => {
    clearBtn.classList.toggle("hidden", !inputEl.value.trim());
    clearInlineError();
  });

  clearBtn.addEventListener("click", () => {
    inputEl.value = "";
    clearBtn.classList.add("hidden");
    clearInlineError();
    inputEl.focus();
  });

  inspectorModal.addEventListener("click", (e) => {
    if (e.target === inspectorModal) closeInspector();
  });

  if (viewLinkSection) {
    const maybeLoadMore = () => {
      if (!currentQuery || !hasMoreResults || isLoadingMore || !hasUserScrolled) return;
      const distFromBottom =
        viewLinkSection.scrollHeight - (viewLinkSection.scrollTop + viewLinkSection.clientHeight);
      if (distFromBottom <= 460) {
        loadMoreResults();
      }
    };

    viewLinkSection.addEventListener(
      "scroll",
      () => {
        if (viewLinkSection.scrollTop > 8) {
          hasUserScrolled = true;
        }
        maybeLoadMore();
      },
      { passive: true }
    );

    viewLinkSection.addEventListener(
      "wheel",
      (e) => {
        if (e.deltaY > 0 && currentResults.length > 0) {
          hasUserScrolled = true;
          maybeLoadMore();
        }
      },
      { passive: true }
    );
  }

  renderRecentChips();

  return {
    inspectDroppedUrl: (url) => {
      inputEl.value = url;
      clearBtn.classList.remove("hidden");
      handleSubmit(url);
    },
    handleClipboardReady: (payload) => {
      if (!payload?.url || !payload?.data) return;
      inputEl.value = payload.url;
      clearBtn.classList.remove("hidden");
      clearInlineError();

      const resp = payload.data;
      if (resp.kind === "SingleVideo") {
        lastEnteredVideo = resp;
        setAmbientThumbnail(resp.thumbnail);
        renderLastEntered();
        if (inspectorModal.classList.contains("hidden")) {
          openSingleInspector(resp);
        }
      } else if (resp.kind === "Playlist") {
        setAmbientThumbnail(resp.thumbnail);
        if (inspectorModal.classList.contains("hidden")) {
          openPlaylistInspector(resp);
        }
      }
    },
  };
}
