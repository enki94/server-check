const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const $ = (id) => document.getElementById(id);
let snap = null;
let editorDirty = false;

function esc(s) {
  return String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]);
}

function ago(ms) {
  if (!ms) return "—";
  const s = Math.max(0, Math.round((Date.now() - ms) / 1000));
  if (s < 60) return `${s}s ago`;
  if (s < 3600) return `${Math.floor(s / 60)}m ago`;
  return `${Math.floor(s / 3600)}h ago`;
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

function renderTimes() {
  document.querySelectorAll("[data-checked]").forEach((td) => {
    td.textContent = ago(Number(td.dataset.checked));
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
  document.querySelectorAll(".tab").forEach((b) => b.classList.toggle("active", b.dataset.tab === name));
  $("tab-status").classList.toggle("hidden", name !== "status");
  $("tab-config").classList.toggle("hidden", name !== "config");
  if (name === "config" && !editorDirty) loadEditor();
}

document.querySelectorAll(".tab").forEach((b) => b.addEventListener("click", () => showTab(b.dataset.tab)));

$("btn-check").addEventListener("click", () => invoke("check_now", { name: null }));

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
  snap = await invoke("get_snapshot");
  render();
  await listen("status-updated", (ev) => {
    snap = ev.payload;
    render();
  });
  setInterval(renderTimes, 1000);
})();
