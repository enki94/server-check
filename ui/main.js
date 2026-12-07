const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const $ = (id) => document.getElementById(id);
let snap = null;
let activitySnap = null;
let activeTab = "status";
let editorDirty = false;

function esc(s) {
  return String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]);
}

function ago(ms) {
  if (!ms) return "—";
  const s = Math.max(0, Math.round((Date.now() - ms) / 1000));
  if (s < 60) return `${s}s ago`;
  if (s < 3600) return `${Math.floor(s / 60)}m ago`;
  if (s < 86400) return `${Math.floor(s / 3600)}h ago`;
  return `${Math.floor(s / 86400)}d ago`;
}

function formatUpdated(iso) {
  if (!iso) return "";
  const ms = Date.parse(iso);
  if (Number.isNaN(ms)) return iso;
  if (Date.now() - ms < 86400 * 1000) return ago(ms);
  const d = new Date(ms);
  const pad = (n) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

function render() {
  if (!snap) return;
  $("overall-dot").className = `dot ${snap.overall}`;
  $("overall-text").textContent = snap.total ? `${snap.up}/${snap.total} up` : "No checks";
  $("config-path").textContent = snap.config_path;

  const err = $("config-error");
  err.classList.toggle("hidden", !snap.config_error);
  err.textContent = snap.config_error ? `Config error (previous config still active): ${snap.config_error}` : "";

  $("empty").classList.toggle("hidden", snap.checks.length > 0);
  $("rows").innerHTML = snap.checks
    .map((c, i) => {
      const r = c.result;
      const status = c.enabled ? (r?.status ?? "unknown") : "unknown";
      const message = !c.enabled ? "disabled" : r ? r.message : "checking…";
      const result = r?.link ? `<a data-link="${esc(r.link)}">${esc(message)}</a>` : esc(message);
      return `<tr class="${c.enabled ? "" : "disabled"}">
        <td><span class="dot ${status}${c.running ? " running" : ""}"></span></td>
        <td>${esc(c.name)}</td>
        <td>${esc(c.kind)}</td>
        <td class="target">${esc(c.target)}</td>
        <td class="message">${result}</td>
        <td class="num">${r?.latency_ms != null ? `${r.latency_ms} ms` : "—"}</td>
        <td class="num" data-checked="${r?.checked_at ?? ""}" title="every ${c.interval_secs}s">${ago(r?.checked_at)}</td>
        <td><button class="icon" data-check="${i}" title="Check now" ${c.enabled ? "" : "disabled"}>↻</button></td>
      </tr>`;
    })
    .join("");
}

function renderActivity() {
  if (!activitySnap) return;
  const badge = $("activity-badge");
  badge.classList.toggle("hidden", !activitySnap.unread);
  badge.textContent = activitySnap.unread ? String(activitySnap.unread) : "";

  $("activity-url").textContent = activitySnap.feed_url ?? "";
  const checkedEl = $("activity-checked");
  checkedEl.dataset.checked = activitySnap.last_checked_at ?? "";
  checkedEl.textContent = activitySnap.running ? "checking…" : ago(activitySnap.last_checked_at);

  const errEl = $("activity-error");
  errEl.classList.toggle("hidden", !activitySnap.error);
  errEl.textContent = activitySnap.error ? `Activity error: ${activitySnap.error}` : "";

  const emptyEl = $("activity-empty");
  if (!activitySnap.enabled) {
    emptyEl.textContent = "GitLab Activity가 비활성화되어 있습니다. Config 탭에서 gitlab.url과 gitlab.token을 설정하세요.";
    emptyEl.classList.remove("hidden");
  } else if (activitySnap.items.length === 0) {
    emptyEl.textContent = activitySnap.running ? "불러오는 중…" : "표시할 활동이 없습니다.";
    emptyEl.classList.remove("hidden");
  } else {
    emptyEl.classList.add("hidden");
  }

  $("activity-list").innerHTML = activitySnap.items
    .map((item) => {
      const title = item.link
        ? `<a class="activity-title" data-link="${esc(item.link)}">${esc(item.title)}</a>`
        : `<span class="activity-title">${esc(item.title)}</span>`;
      const summary = item.summary
        ? `<div class="activity-summary">${esc(item.summary)}</div>`
        : "";
      const time = formatUpdated(item.updated);
      return `<article class="activity-item${item.is_new ? " is-new" : ""}">
        <div class="activity-head">
          ${item.is_new ? '<span class="dot pending" title="New"></span>' : ""}
          ${title}
        </div>
        ${summary}
        <div class="activity-meta">
          <span>${esc(item.author)}</span>
          <span title="${esc(item.updated)}">${esc(time)}</span>
        </div>
      </article>`;
    })
    .join("");
}

function renderTimes() {
  document.querySelectorAll("[data-checked]").forEach((el) => {
    if (el.id === "activity-checked" && activitySnap?.running) return;
    el.textContent = ago(Number(el.dataset.checked));
  });
}

async function loadEditor() {
  try {
    $("editor").value = await invoke("read_config");
    editorDirty = false;
    setSaveMsg("");
  } catch (e) {
    setSaveMsg(String(e), true);
  }
}

function setSaveMsg(text, isError = false) {
  const el = $("save-msg");
  el.textContent = text;
  el.classList.toggle("error", isError);
}

function showTab(name) {
  activeTab = name;
  document.querySelectorAll(".tab").forEach((b) => b.classList.toggle("active", b.dataset.tab === name));
  $("tab-status").classList.toggle("hidden", name !== "status");
  $("tab-activity").classList.toggle("hidden", name !== "activity");
  $("tab-config").classList.toggle("hidden", name !== "config");
  if (name === "config" && !editorDirty) loadEditor();
  if (name === "activity" && activitySnap?.unread > 0) {
    invoke("mark_activity_read");
  }
}

document.querySelectorAll(".tab").forEach((b) => b.addEventListener("click", () => showTab(b.dataset.tab)));

$("btn-check").addEventListener("click", () => invoke("check_now", { name: null }));
$("btn-refresh-activity").addEventListener("click", () => invoke("refresh_activity"));

$("activity-list").addEventListener("click", (ev) => {
  const link = ev.target.closest("[data-link]");
  if (link) invoke("open_link", { url: link.dataset.link });
});

document.addEventListener("visibilitychange", () => {
  if (!document.hidden && activeTab === "activity" && activitySnap?.unread > 0) {
    invoke("mark_activity_read");
  }
});

$("rows").addEventListener("click", (ev) => {
  const link = ev.target.closest("[data-link]");
  if (link) return invoke("open_link", { url: link.dataset.link });
  const btn = ev.target.closest("[data-check]");
  if (btn) invoke("check_now", { name: snap.checks[Number(btn.dataset.check)].name });
});

$("editor").addEventListener("input", () => {
  editorDirty = true;
  setSaveMsg("Unsaved changes");
});

$("editor").addEventListener("keydown", (ev) => {
  if (ev.key === "Tab") {
    ev.preventDefault();
    document.execCommand("insertText", false, "  ");
  }
  if ((ev.metaKey || ev.ctrlKey) && ev.key === "s") {
    ev.preventDefault();
    $("btn-save").click();
  }
});

$("btn-save").addEventListener("click", async () => {
  try {
    await invoke("save_config", { text: $("editor").value });
    editorDirty = false;
    setSaveMsg("Saved and reloaded ✓");
  } catch (e) {
    setSaveMsg(`Not saved: ${e}`, true);
  }
});

$("btn-revert").addEventListener("click", loadEditor);
$("btn-open-file").addEventListener("click", () => invoke("open_config_file").catch((e) => setSaveMsg(String(e), true)));

(async () => {
  [snap, activitySnap] = await Promise.all([invoke("get_snapshot"), invoke("get_activity")]);
  render();
  renderActivity();
  await listen("status-updated", (ev) => {
    snap = ev.payload;
    render();
  });
  await listen("activity-updated", (ev) => {
    activitySnap = ev.payload;
    renderActivity();
    if (activeTab === "activity" && !document.hidden && activitySnap.unread > 0) {
      invoke("mark_activity_read");
    }
  });
  await listen("navigate-tab", (ev) => {
    if (typeof ev.payload === "string") showTab(ev.payload);
  });
  setInterval(renderTimes, 1000);
})();
