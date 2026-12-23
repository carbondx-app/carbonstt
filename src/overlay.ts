import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { applyLook, applyOpacity, setLevel, sourceName, type Look } from "./overlay-look";
import { prettyShortcut } from "./shortcut";
import "./tooltip";

interface TranscriptPayload {
  finals: string;
  partial: string;
}

interface StatusPayload {
  text: string;
  state: "idle" | "connecting" | "recording" | "finishing" | "error" | "notice" | "held";
  /** Provider name, or the message for "error", "notice" and "held". */
  detail?: string;
  open_settings?: boolean;
}

interface OverlayPrefs extends Look {
  show_level: boolean;
  show_timer: boolean;
  /** Empty with fewer than two profiles. */
  profile: string;
  position: string;
  remember_geometry: boolean;
  geometry: string;
  show_overlay: boolean;
  active_provider: string;
  provider_name: string;
  hotkeys: { toggle: string; commit: string; discard: string; settings: string };
  data_dir: string;
}

const transcriptEl = document.getElementById("transcript")!;
const statusPillEl = document.getElementById("status-pill")!;
const statusLabelEl = document.getElementById("status-label")!;
const btnCancel = document.getElementById("btn-cancel")!;
const btnRecord = document.getElementById("btn-record")!;
const btnCommit = document.getElementById("btn-commit")!;
const btnCopy = document.getElementById("btn-copy")!;
const levelMeterEl = document.getElementById("level-meter")!;
const cardEl = document.getElementById("overlay-card")!;
const btnSettings = document.getElementById("btn-settings")!;

let prefs: OverlayPrefs | null = null;
let transcript: TranscriptPayload = { finals: "", partial: "" };
let status: StatusPayload = { text: "idle", state: "idle" };

/** Below this peak (percent) the microphone counts as silent, as in the microphone test. */
const SILENT_LEVEL = 2;
const SILENT_AFTER_MS = 3000;
let recordingSince = 0;
let soundHeard = false;
let stoppingIn: number | null = null;
/** The provider answers. If it does not, text is delayed or lost. */
let connected = true;
let clockTimer: number | undefined;
let copied = false;

function setTooltip(el: HTMLElement, label: string, shortcut = "") {
  const keys = prettyShortcut(shortcut);
  el.dataset.tooltip = keys ? `${label} (${keys})` : label;
  if (el.ariaLabel !== label) el.ariaLabel = label;
}

function applyPrefs(next: OverlayPrefs) {
  prefs = next;
  applyLook(document.documentElement, cardEl, next);
  setTooltip(btnCancel, "Cancel & discard", next.hotkeys.discard);
  setTooltip(btnSettings, "Settings", next.hotkeys.settings);
  setTooltip(btnRecord, "Start dictation", next.hotkeys.toggle);
  renderTranscript();
  renderStatus();
}

function hasMessage(): boolean {
  return status.state === "error" || status.state === "notice" || status.state === "held";
}

function messageElement(): HTMLElement {
  const el = document.createElement("span");
  el.className = `transcript-message${status.state === "error" ? " error" : ""}`;
  const insertKey = prettyShortcut(prefs?.hotkeys.commit ?? "");
  const hint =
    status.state === "held"
      ? `Text kept, not inserted. ${insertKey ? `Press ${insertKey}` : "Click ✓"} to insert.`
      : status.open_settings
        ? "Click ⚙ to open Settings."
        : "";
  const message = (status.detail ?? "").trim();
  const separator = message && !/[.!?]$/.test(message) ? "." : "";
  el.textContent = `${message}${separator} ${hint}`.trim();
  return el;
}

function renderTranscript() {
  const { finals, partial } = transcript;
  if (hasMessage()) {
    transcriptEl.replaceChildren(messageElement(), document.createTextNode(finals + partial));
    transcriptEl.scrollTop = 0;
    return;
  }
  if (!finals && !partial) {
    const keys = prettyShortcut(prefs?.hotkeys.toggle ?? "");
    const placeholder = document.createElement("span");
    placeholder.className = "transcript-placeholder";
    const listening = status.state === "recording";
    placeholder.textContent = listening ? "Listening..." : keys ? `Press ${keys} to dictate...` : "Click ● to dictate...";
    transcriptEl.replaceChildren(placeholder);
    return;
  }
  const safeFinals = escapeHtml(finals);
  const safePartial = escapeHtml(partial);
  // The engine puts any needed space at the start of `partial`.
  transcriptEl.innerHTML = `${safeFinals}<span class="transcript-partial">${safePartial}</span>`;
  transcriptEl.scrollTop = transcriptEl.scrollHeight;
  transcriptEl.scrollLeft = transcriptEl.scrollWidth;
}

function elapsed(): string {
  const seconds = Math.floor((Date.now() - recordingSince) / 1000);
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`;
}

function recordingLabel(): { label: string; warn: boolean } {
  if (!connected) return { label: "no connection - text may be lost", warn: true };
  if (!soundHeard && Date.now() - recordingSince >= SILENT_AFTER_MS) {
    return { label: "no sound - check microphone", warn: true };
  }
  if (stoppingIn !== null) return { label: `stopping in ${stoppingIn} s`, warn: true };
  const source = sourceName(prefs?.profile, status.detail);
  const time = prefs?.show_timer ? ` ${elapsed()}` : "";
  return { label: `recording${time}${source && ` - ${source}`}`, warn: false };
}

function renderStatus() {
  const { text, state, detail } = status;
  const recording = state === "recording";
  const held = state === "held";
  let label = text;
  let warn = state === "notice" || held;
  if (recording) {
    ({ label, warn } = recordingLabel());
  } else if (held && copied) {
    label = "copied";
  } else if (!hasMessage()) {
    // While idle the provider can be changed in Settings, so `detail` may be out of date.
    const suffix = sourceName(prefs?.profile, state === "idle" ? prefs?.provider_name : detail);
    if (suffix) label = `${text} - ${suffix}`;
  }
  // One line has room for the dot, not for what is as expected. Problems keep their text.
  const brief = Boolean(prefs?.compact) && !warn && !hasMessage();
  statusPillEl.classList.toggle("brief", brief);
  statusLabelEl.textContent = brief ? (recording && prefs?.show_timer ? elapsed() : "") : label;
  if (brief) statusPillEl.dataset.tooltip = label;
  else delete statusPillEl.dataset.tooltip;
  statusPillEl.classList.toggle("recording", recording);
  statusPillEl.classList.toggle("error", state === "error");
  statusPillEl.classList.toggle("warn", warn);

  // One line shows the latest words. Its width changes with the status next to it.
  transcriptEl.scrollLeft = hasMessage() ? 0 : transcriptEl.scrollWidth;

  levelMeterEl.style.display = recording && prefs?.show_level ? "inline-flex" : "none";

  const active = recording || state === "connecting" || state === "finishing";
  btnRecord.style.display = active ? "none" : "inline-flex";
  btnCommit.style.display = active || held ? "inline-flex" : "none";
  btnCopy.style.display = held ? "inline-flex" : "none";
  const { commit, toggle, discard } = prefs?.hotkeys ?? { commit: "", toggle: "", discard: "" };
  setTooltip(btnCommit, held ? "Insert" : "Commit & paste", held ? commit : commit || toggle);
  setTooltip(btnCancel, held ? "Dismiss" : "Cancel & discard", discard);
}

function applyStatus(next: StatusPayload) {
  const started = next.state === "recording" && status.state !== "recording";
  status = next;
  copied = false;
  if (started) {
    recordingSince = Date.now();
    soundHeard = false;
    stoppingIn = null;
    connected = true;
    window.clearInterval(clockTimer);
    clockTimer = window.setInterval(renderStatus, 500);
  } else if (next.state !== "recording") {
    window.clearInterval(clockTimer);
    setLevel(levelMeterEl, 0);
  }
  renderTranscript();
  renderStatus();
}

function escapeHtml(raw: string): string {
  return raw
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;");
}

btnCancel.addEventListener("click", () => invoke("cancel_dictation").catch(console.error));
btnRecord.addEventListener("click", () => invoke("toggle_dictation").catch(console.error));
btnCommit.addEventListener("click", () => invoke("commit_and_stop").catch(console.error));
btnCopy.addEventListener("click", async () => {
  try {
    await invoke("copy_text", { text: (transcript.finals + transcript.partial).trim() });
    copied = true;
    renderStatus();
  } catch (err) {
    console.error("Copy failed:", err);
  }
});
btnSettings.addEventListener("click", () => invoke("open_settings").catch(console.error));

document.addEventListener("contextmenu", (event) => {
  event.preventDefault();
  invoke("show_overlay_menu").catch(console.error);
});

listen<TranscriptPayload>("dictation://text", (e) => {
  transcript = e.payload;
  renderTranscript();
});
listen<StatusPayload>("dictation://status", (e) => applyStatus(e.payload));
listen<number>("dictation://level", (e) => {
  if (status.state !== "recording") return;
  setLevel(levelMeterEl, e.payload);
  if (e.payload >= SILENT_LEVEL && !soundHeard) {
    soundHeard = true;
    renderStatus();
  }
});
listen<number | null>("dictation://stopping", (e) => {
  stoppingIn = e.payload;
  renderStatus();
});
listen<boolean>("dictation://connected", (e) => {
  connected = e.payload;
  renderStatus();
});
listen<OverlayPrefs>("overlay://prefs", (e) => applyPrefs(e.payload));
listen<number>("overlay://opacity", (e) => {
  if (prefs) applyOpacity(document.documentElement, { ...prefs, opacity: e.payload });
});

const userStyle = document.createElement("style");

/** The user's overlay.css comes last, so it wins over the built-in styles. */
async function loadUserCss() {
  userStyle.textContent = await invoke<string>("get_overlay_css").catch(() => "");
  document.head.appendChild(userStyle);
}
listen("overlay://css", () => void loadUserCss());
void loadUserCss();

let geometrySaveTimer: number | undefined;
let readyForGeometrySave = false;

function scheduleGeometrySave() {
  if (!readyForGeometrySave) return;
  if (geometrySaveTimer !== undefined) {
    window.clearTimeout(geometrySaveTimer);
  }
  geometrySaveTimer = window.setTimeout(() => {
    invoke("save_overlay_geometry").catch(console.error);
  }, 400);
}

async function initOverlay() {
  try {
    applyPrefs(await invoke<OverlayPrefs>("get_overlay_prefs"));
  } catch (err) {
    console.error("Failed to load overlay prefs:", err);
  }

  const win = getCurrentWindow();
  await win.onMoved(scheduleGeometrySave);
  await win.onResized(scheduleGeometrySave);

  // Delay enabling auto-save briefly so initial startup positioning does not trigger a write.
  window.setTimeout(() => {
    readyForGeometrySave = true;
  }, 500);
}

void initOverlay();
