import { api } from "./api.js";
import { escapeHtml, formatBytes } from "./view-link.js";

export function createSettingsView({ getSettings, onSettingsUpdated }) {
  const containerEl = document.getElementById("settings-container");
  const refreshDiagBtn = document.getElementById("settings-refresh-diag");
  let sysStatus = null;
  let updateState = {
    checking: false,
    installing: false,
    progressPct: 0,
    statusText: "",
    info: null,
    error: "",
  };

  api.listen("update:progress", (e) => {
    const p = e.payload || {};
    updateState.installing = true;
    updateState.progressPct = Number(p.progress_pct || 0);
    updateState.statusText =
      p.stage === "installing"
        ? "Installing update & relaunching..."
        : `Downloading update (${updateState.progressPct.toFixed(0)}%)...`;
    const bar = containerEl.querySelector("#update-progress-fill");
    const txt = containerEl.querySelector("#update-status-text");
    if (bar) bar.style.width = `${updateState.progressPct.toFixed(1)}%`;
    if (txt) txt.textContent = updateState.statusText;
  });

  async function checkUpdates() {
    updateState.checking = true;
    updateState.error = "";
    updateState.statusText = "Checking GitHub Releases...";
    render();
    try {
      const info = await api.checkAppUpdate();
      updateState.info = info;
      updateState.statusText = info.update_available
        ? `Update available: v${info.latest_version}`
        : `Up to date (v${info.current_version})`;
    } catch (err) {
      updateState.error = String(err);
      updateState.statusText = "";
    } finally {
      updateState.checking = false;
      render();
    }
  }

  async function loadAndRender() {
    try {
      sysStatus = await api.getSystemStatus();
    } catch {}
    render();
  }

  async function persist(patch) {
    const current = getSettings();
    const next = { ...current, ...patch };
    const saved = await api.saveSettings(next);
    onSettingsUpdated(saved);
    render();
  }

  function render() {
    const s = getSettings();
    const bins = sysStatus?.binaries;
    const ariaFound = Boolean(bins?.aria2c?.found);
    const frags = Math.min(8, Math.max(1, Number(s.concurrent_fragments ?? 6)));
    const forceIpv4 = s.force_ipv4 !== false;
    const useAria2c = Boolean(s.use_aria2c) && ariaFound;
    const diagPills = bins
      ? `
        <span class="diag-pill">yt-dlp: ${bins.yt_dlp.found ? `OK (${escapeHtml(bins.yt_dlp.source)})` : "MISSING"}</span>
        <span class="diag-pill">ffmpeg: ${bins.ffmpeg.found ? `OK (${escapeHtml(bins.ffmpeg.source)})` : (bins.ffmpeg.source === "missing_dlls" ? "MISSING DLLs" : "MISSING")}</span>
        <span class="diag-pill">aria2c: ${ariaFound ? `OK (${escapeHtml(bins.aria2c.source)})` : "Not Found"}</span>
        <span class="diag-pill">JS Runtime: ${escapeHtml(bins.js_runtime || "None")}</span>
        <span class="diag-pill">HW Encoder: ${escapeHtml(sysStatus.hw_encoder || "libx264")}</span>
        <span class="diag-pill">Disk Free: ${escapeHtml(formatBytes(sysStatus.free_bytes))}</span>
        <span class="diag-pill">Network: ${sysStatus.metered ? "Metered" : "Unmetered"}</span>
      `
      : `<span class="diag-pill">Loading diagnostics...</span>`;

    const binaryWarnings = [];
    if (bins && !bins.yt_dlp.found) {
      binaryWarnings.push("yt-dlp.exe was not detected. Place yt-dlp.exe in <code>resources/bin/</code> or install on PATH.");
    }
    if (bins && !bins.ffmpeg.found) {
      binaryWarnings.push(
        bins.ffmpeg.error
          ? escapeHtml(bins.ffmpeg.error)
          : "ffmpeg.exe was not detected. Place a static/essentials ffmpeg.exe in <code>resources/bin/</code> or install on PATH."
      );
    }

    containerEl.innerHTML = `
      <section class="glass-panel glass-bezel">
        <span class="micro-label">Appearance & Navigation</span>
        <div class="setting-row">
          <span class="setting-label">Navigation Bar Position</span>
          <div class="segmented-pill">
            ${["left", "right", "top", "bottom"]
              .map(
                (pos) =>
                  `<button type="button" class="switch-btn nav-pos-btn ${
                    (s.nav_position || "left") === pos ? "active" : ""
                  }" data-pos="${pos}">${pos.toUpperCase()}</button>`
              )
              .join("")}
          </div>
          <span style="font-size:11.5px;color:var(--text-muted);">
            Switches dock edge and adapts vertical/horizontal spring page transitions immediately.
          </span>
        </div>
      </section>

      <section class="glass-panel glass-bezel">
        <span class="micro-label">Storage & Defaults</span>
        <div class="setting-row">
          <span class="setting-label">Download Directory</span>
          <div style="display:flex;gap:8px;">
            <input id="set-dl-dir" class="glass-input" type="text" value="${escapeHtml(s.download_dir)}" readonly />
            <button id="pick-folder-btn" type="button" class="btn-pill">Browse</button>
            <button id="open-dl-folder-btn" type="button" class="btn-pill">Go to Folder</button>
          </div>
        </div>
        <div style="display:grid;grid-template-columns:1fr 1fr;gap:12px;">
          <div class="setting-row">
            <span class="setting-label">Default Video Container</span>
            <select id="set-v-container" class="glass-select">
              ${["mp4", "mkv", "webm"]
                .map((c) => `<option value="${c}" ${s.default_video_container === c ? "selected" : ""}>${c.toUpperCase()}</option>`)
                .join("")}
            </select>
          </div>
          <div class="setting-row">
            <span class="setting-label">Default Audio Format</span>
            <select id="set-a-format" class="glass-select">
              ${["mp3", "m4a", "opus"]
                .map((c) => `<option value="${c}" ${s.default_audio_format === c ? "selected" : ""}>${c.toUpperCase()}</option>`)
                .join("")}
            </select>
          </div>
        </div>
        <div class="setting-row">
          <span class="setting-label">Default Subtitle Language</span>
          <select id="set-sub-lang" class="glass-select">
            <option value="none" ${s.default_subtitle_lang === "none" ? "selected" : ""}>None</option>
            <option value="en" ${s.default_subtitle_lang === "en" ? "selected" : ""}>English (en)</option>
          </select>
        </div>
      </section>

      <section class="glass-panel glass-bezel">
        <span class="micro-label">Extraction & Network</span>
        <div style="display:grid;grid-template-columns:1fr 1fr;gap:12px;">
          <div class="setting-row">
            <span class="setting-label">Cookie Browser</span>
            <select id="set-cookie-browser" class="glass-select">
              ${[
                ["none", "None"],
                ["zen", "Zen Browser"],
                ["chrome", "Chrome"],
                ["firefox", "Firefox"],
                ["brave", "Brave"],
                ["edge", "Edge"],
              ]
                .map(([val, label]) => `<option value="${val}" ${s.cookie_browser === val ? "selected" : ""}>${label}</option>`)
                .join("")}
            </select>
          </div>
          <div class="setting-row">
            <span class="setting-label">Metered Network Behavior</span>
            <select id="set-metered" class="glass-select">
              <option value="ask" ${s.metered_behavior === "ask" ? "selected" : ""}>Ask Before Downloading</option>
              <option value="pause" ${s.metered_behavior === "pause" ? "selected" : ""}>Pause Automatically</option>
              <option value="allow" ${s.metered_behavior === "allow" ? "selected" : ""}>Allow Always</option>
            </select>
          </div>
        </div>
        <div style="display:grid;grid-template-columns:140px 1fr;gap:12px;">
          <div class="setting-row">
            <span class="setting-label">Max Concurrent</span>
            <select id="set-concurrency" class="glass-select">
              ${[1, 2, 3, 4, 5]
                .map((n) => `<option value="${n}" ${s.max_concurrent_downloads === n ? "selected" : ""}>${n}</option>`)
                .join("")}
            </select>
          </div>
          <div class="setting-row">
            <span class="setting-label">Preset Custom yt-dlp Args</span>
            <input id="set-custom-args" class="glass-input" type="text" value="${escapeHtml(s.custom_ytdlp_args)}" placeholder="--limit-rate 10M" />
          </div>
        </div>
        <div class="setting-row">
          <span class="setting-label">Concurrent Fragments</span>
          <div class="glass-range-row">
            <input id="set-concurrent-fragments" class="glass-range" type="range" min="1" max="8" step="1" value="${frags}" />
            <span id="set-concurrent-fragments-val" class="glass-range-badge">${frags}</span>
          </div>
          <span class="setting-hint">6 recommended — higher values risk YouTube rate limits</span>
        </div>
        <label class="glass-toggle-row">
          <div class="glass-toggle-meta">
            <span class="glass-toggle-title">Force IPv4</span>
            <span class="setting-hint">Routes streams over IPv4 to avoid shared IPv6 /64 CDN throttling</span>
          </div>
          <span class="glass-toggle">
            <input id="set-force-ipv4" type="checkbox" ${forceIpv4 ? "checked" : ""} />
            <span class="glass-toggle-track"></span>
          </span>
        </label>
        <label class="glass-toggle-row ${ariaFound ? "" : "is-disabled"}">
          <div class="glass-toggle-meta">
            <span class="glass-toggle-title">Use aria2c Accelerator</span>
            <span class="setting-hint">${ariaFound ? "Multi-connection HTTP acceleration (-x 8 -s 8 -k 1M)" : "aria2c.exe not found in resources/bin or PATH"}</span>
          </div>
          <span class="glass-toggle">
            <input id="set-use-aria2c" type="checkbox" ${useAria2c ? "checked" : ""} ${ariaFound ? "" : "disabled"} />
            <span class="glass-toggle-track"></span>
          </span>
        </label>
        <label class="checkbox-row" style="margin-top:4px;">
          <input id="set-clipboard-watcher" type="checkbox" ${s.clipboard_watcher !== false ? "checked" : ""} />
          <span>Clipboard Watcher (Auto-inspect copied media URLs in background)</span>
        </label>
        <div class="setting-row">
          <span class="setting-label">Cookies File (cookies.txt Fallback)</span>
          <div style="display:flex;gap:8px;">
            <input id="set-cookies-file" class="glass-input" type="text" value="${escapeHtml(s.cookies_file || "")}" placeholder="Optional Netscape cookies.txt path" readonly />
            <button id="pick-cookies-btn" type="button" class="btn-pill">Browse</button>
            <button id="clear-cookies-btn" type="button" class="btn-pill">Clear</button>
          </div>
        </div>
      </section>

      <section class="glass-panel glass-bezel">
        <span class="micro-label">System Diagnostics</span>
        <div class="diag-pills">${diagPills}</div>
        ${
          binaryWarnings.length
            ? `<div style="font-size:12px;color:var(--text-secondary);display:flex;flex-direction:column;gap:6px;">${binaryWarnings.map((w) => `<div>${w}</div>`).join("")}</div>`
            : ""
        }
      </section>

      <section class="glass-panel glass-bezel">
        <span class="micro-label">App Updates · GitHub Releases</span>
        <div style="display:flex;align-items:center;justify-content:space-between;gap:12px;flex-wrap:wrap;">
          <div style="display:flex;flex-direction:column;gap:3px;">
            <span style="font-size:13px;font-weight:600;color:var(--text-primary);">
              Vloader ${updateState.info ? `v${escapeHtml(updateState.info.current_version)}` : "v1.1.0"}
            </span>
            <span id="update-status-text" class="setting-hint">
              ${
                updateState.error
                  ? escapeHtml(updateState.error)
                  : escapeHtml(updateState.statusText || "Check ZaneYeet/vloader for new releases")
              }
            </span>
          </div>
          <div style="display:flex;gap:8px;align-items:center;">
            <button id="check-update-btn" type="button" class="btn-pill" ${updateState.checking || updateState.installing ? "disabled" : ""}>
              ${updateState.checking ? "Checking..." : "Check for Updates"}
            </button>
            ${
              updateState.info?.update_available && updateState.info?.download_url
                ? `<button id="install-update-btn" type="button" class="btn-pill primary" ${updateState.installing ? "disabled" : ""}>
                    ${updateState.installing ? "Updating..." : `Update to v${escapeHtml(updateState.info.latest_version)} & Relaunch`}
                  </button>`
                : ""
            }
          </div>
        </div>
        ${
          updateState.installing
            ? `<div class="dl-progress-track"><div id="update-progress-fill" class="dl-progress-fill" style="width:${updateState.progressPct.toFixed(1)}%"></div></div>`
            : ""
        }
      </section>
    `;

    containerEl.querySelectorAll(".nav-pos-btn").forEach((btn) => {
      btn.addEventListener("click", () => persist({ nav_position: btn.dataset.pos }));
    });

    containerEl.querySelector("#pick-folder-btn").addEventListener("click", async () => {
      const picked = await api.pickDownloadFolder();
      if (picked) {
        await persist({ download_dir: picked });
        loadAndRender();
      }
    });

    containerEl.querySelector("#open-dl-folder-btn").addEventListener("click", () => {
      api.openDownloadFolder().catch((e) => alert(String(e)));
    });

    containerEl.querySelector("#set-v-container").addEventListener("change", (e) => {
      persist({ default_video_container: e.target.value });
    });
    containerEl.querySelector("#set-a-format").addEventListener("change", (e) => {
      persist({ default_audio_format: e.target.value });
    });
    containerEl.querySelector("#set-sub-lang").addEventListener("change", (e) => {
      persist({ default_subtitle_lang: e.target.value });
    });
    containerEl.querySelector("#set-cookie-browser").addEventListener("change", (e) => {
      persist({ cookie_browser: e.target.value });
    });
    containerEl.querySelector("#set-metered").addEventListener("change", (e) => {
      persist({ metered_behavior: e.target.value });
    });
    containerEl.querySelector("#set-concurrency").addEventListener("change", (e) => {
      persist({ max_concurrent_downloads: Number(e.target.value) });
    });
    containerEl.querySelector("#set-custom-args").addEventListener("change", (e) => {
      persist({ custom_ytdlp_args: e.target.value.trim() });
    });
    const fragInput = containerEl.querySelector("#set-concurrent-fragments");
    const fragVal = containerEl.querySelector("#set-concurrent-fragments-val");
    fragInput.addEventListener("input", (e) => {
      fragVal.textContent = e.target.value;
    });
    fragInput.addEventListener("change", (e) => {
      persist({ concurrent_fragments: Number(e.target.value) });
    });
    containerEl.querySelector("#set-force-ipv4").addEventListener("change", (e) => {
      persist({ force_ipv4: e.target.checked });
    });
    const ariaToggle = containerEl.querySelector("#set-use-aria2c");
    if (ariaToggle && !ariaToggle.disabled) {
      ariaToggle.addEventListener("change", (e) => {
        persist({ use_aria2c: e.target.checked });
      });
    }
    containerEl.querySelector("#set-clipboard-watcher").addEventListener("change", (e) => {
      persist({ clipboard_watcher: e.target.checked });
    });
    containerEl.querySelector("#pick-cookies-btn").addEventListener("click", async () => {
      const picked = await api.pickCookiesFile();
      if (picked) {
        await persist({ cookies_file: picked });
      }
    });
    containerEl.querySelector("#clear-cookies-btn").addEventListener("click", () => {
      persist({ cookies_file: "" });
    });
    containerEl.querySelector("#check-update-btn")?.addEventListener("click", checkUpdates);
    containerEl.querySelector("#install-update-btn")?.addEventListener("click", async () => {
      const url = updateState.info?.download_url;
      if (!url || updateState.installing) return;
      updateState.installing = true;
      updateState.progressPct = 0;
      updateState.error = "";
      updateState.statusText = "Starting update download...";
      render();
      try {
        await api.installAppUpdate(url);
      } catch (err) {
        updateState.installing = false;
        updateState.error = String(err);
        render();
      }
    });
  }

  refreshDiagBtn.addEventListener("click", loadAndRender);

  return { loadAndRender };
}
