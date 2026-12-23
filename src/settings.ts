import { getVersion } from "@tauri-apps/api/app";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { enableAgain, replaceKeepingFocus } from "./focus";
import { prettyShortcut } from "./shortcut";
import { discardEdits, initReplacements, loadReplacements, saveOpenFile, unsavedFile } from "./replacements";
import { fetchOverview, initProfiles, languageName, LEVEL_NAMES, loadProfiles } from "./profiles";
import { initAppRules, renderAppRules, type AppRule } from "./app-rules";
import { initStatistics, loadStatistics } from "./statistics";
import { chosenDevice, fillDevices, saveDevice } from "./devices";
import { renderFileList, type FileInfo } from "./file-list";
import { initOverlayDesign, previewLook, renderPreview, type LookConfig } from "./overlay-design";
import { initTermMenu, openForText } from "./term-menu";
import { initSetup, openSetup } from "./setup";
import "./tooltip";

interface FieldOption {
  label: string;
  value: string;
}

interface ProviderField {
  key: string;
  label: string;
  type: "secret" | "select" | "multi_select" | "text" | "textarea" | "bool" | "number";
  required?: boolean;
  default?: unknown;
  options?: Array<string | FieldOption>;
  placeholder?: string;
  help?: string;
  min?: number;
  max?: number;
}

interface ProviderSummary {
  id: string;
  display_name: string;
  description?: string;
  vocabulary_supported: boolean;
  vocabulary_max_terms: number;
  active: boolean;
  fields: ProviderField[];
}

interface ProviderSettings {
  values: Record<string, unknown>;
  secret_error?: string | null;
}

interface OverlayPrefs {
  opacity: number;
  position: string;
  remember_geometry: boolean;
  geometry: string;
  show_overlay: boolean;
  active_provider: string;
  data_dir: string;
}

interface HotkeyConfig {
  toggle: string;
  commit: string;
  discard: string;
  settings: string;
  history: string;
  quit: string;
  reinsert: string;
  hold: string;
  next_profile: string;
}

interface AppConfig extends LookConfig {
  active_provider: string;
  providers: Record<string, Record<string, unknown>>;
  active_vocabularies: string[];
  portable_secrets: boolean;
  input_device: string;
  input_device_hostapi: string;
  use_clipboard: boolean;
  restore_clipboard: boolean;
  append_space: boolean;
  wait_for_final: boolean;
  show_overlay: boolean;
  overlay_position: string;
  overlay_remember_geometry: boolean;
  overlay_geometry: string;
  overlay_auto_hide: boolean;
  debug_logging: boolean;
  history_mode: string;
  paste_delay_ms: number;
  restore_delay_ms: number;
  idle_stop_secs: number;
  max_minutes: number;
  hotkeys: HotkeyConfig;
  app_rules: AppRule[];
  setup_done: boolean;
  template_auto_commit: boolean;
}

interface HistoryEntry {
  time: string;
  provider: string;
  text: string;
  status: "inserted" | "discarded" | "not_inserted";
}

const HISTORY_LIMIT = 50;

const tabs = document.querySelectorAll<HTMLButtonElement>(".nav-tab");
const panels = document.querySelectorAll<HTMLElement>(".tab-panel");

function selectTab(target: string) {
  // Overlay Design is a page of Behaviour, without a tab of its own.
  const tab = target === "overlay-design" ? "behaviour" : target;
  tabs.forEach((t) => {
    t.classList.toggle("active", t.dataset.tab === tab);
    if (t.dataset.tab === tab) t.setAttribute("aria-current", "page");
    else t.removeAttribute("aria-current");
  });
  panels.forEach((p) => p.classList.toggle("active", p.id === `tab-${target}`));
  if (target === "providers") {
    showActiveProvider();
  } else if (target === "history") {
    void loadHistory();
  } else if (target === "vocabulary") {
    void loadVocabFiles();
  } else if (target === "replacements") {
    void loadReplacements();
    void loadBehaviour();
  } else if (target === "profiles") {
    void loadProfiles();
  } else if (target === "statistics") {
    void loadStatistics();
    void loadBehaviour();
  } else if (target === "microphone") {
    void loadDevices();
  } else if (target === "hotkeys") {
    void loadHotkeys();
  } else if (tab === "behaviour") {
    void loadBehaviour();
  }
  if (target !== "hotkeys") endCapture();
  askAboutUnsaved([]);
}

tabs.forEach((tab) => tab.addEventListener("click", () => selectTab(tab.dataset.tab!)));
listen<string>("settings://tab", (e) => selectTab(e.payload));

listen("settings://opened", () => {
  if (document.getElementById("tab-providers")!.classList.contains("active")) showActiveProvider();
});

let appConfig: AppConfig | null = null;
let providers: ProviderSummary[] = [];
let selectedProviderId = "";
let activeProviderId = "";
/** Unsaved edits per provider id; only edited fields are sent to the backend. */
const providerDrafts = new Map<string, Record<string, unknown>>();
let detailRenderSeq = 0;

let vocabFiles: FileInfo[] = [];
let selectedVocabName = "";
let vocabDirty = false;
const vocabContentCache = new Map<string, string>();
let deleteVocabConfirmTimer: number | undefined;
let clearHistoryConfirmTimer: number | undefined;

let historyEntries: HistoryEntry[] = [];

const opacityRangeEl = document.getElementById("overlay-opacity-range") as HTMLInputElement | null;
const opacityValueEl = document.getElementById("overlay-opacity-value");
const dataDirPathEl = document.getElementById("data-dir-path");
const activeProfilePillEl = document.getElementById("active-profile-pill") as HTMLSelectElement;
const activeProviderPillEl = document.getElementById("active-provider-pill") as HTMLSelectElement;
const topbarStatusEl = document.getElementById("topbar-status") as HTMLElement;

const vocabFileListEl = document.getElementById("vocab-file-list") as HTMLElement;
const vocabEditorEl = document.getElementById("vocab-editor") as HTMLTextAreaElement;
const vocabEditorTitleEl = document.getElementById("vocab-editor-title") as HTMLElement;
const vocabEditorCountEl = document.getElementById("vocab-editor-count") as HTMLElement;
const vocabCapPillEl = document.getElementById("vocab-cap-pill") as HTMLElement;
const vocabStatusEl = document.getElementById("vocab-status") as HTMLElement;
const btnVocabSave = document.getElementById("btn-vocab-save") as HTMLButtonElement;
const btnVocabOpen = document.getElementById("btn-vocab-open") as HTMLButtonElement;
const btnVocabExport = document.getElementById("btn-vocab-export") as HTMLButtonElement;
const btnVocabDelete = document.getElementById("btn-vocab-delete") as HTMLButtonElement;
const vocabNewFormEl = document.getElementById("vocab-new-form") as HTMLElement;
const vocabNewNameEl = document.getElementById("vocab-new-name") as HTMLInputElement;
const vocabImportInputEl = document.getElementById("vocab-import-input") as HTMLInputElement;

const historySearchEl = document.getElementById("history-search") as HTMLInputElement;
const historyCountPillEl = document.getElementById("history-count-pill") as HTMLElement;
const historyListEl = document.getElementById("history-list") as HTMLElement;
const historyStatusEl = document.getElementById("history-status") as HTMLElement;
const btnHistoryClear = document.getElementById("btn-history-clear") as HTMLButtonElement;

function escapeHtml(raw: string): string {
  return raw
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

function parseVocabTerms(raw: string): string[] {
  return raw
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter((line) => line.length > 0 && !line.startsWith("#"));
}

function setInlineStatus(el: HTMLElement | null, message: string, kind: "ok" | "err" | "" = "") {
  if (!el) return;
  el.textContent = message;
  el.className = `inline-status${kind ? ` ${kind}` : ""}`;
}

function resetDeleteVocabConfirm() {
  if (deleteVocabConfirmTimer !== undefined) {
    window.clearTimeout(deleteVocabConfirmTimer);
    deleteVocabConfirmTimer = undefined;
  }
  btnVocabDelete.textContent = "Delete";
  btnVocabDelete.classList.remove("btn-danger-confirm");
}

function resetClearHistoryConfirm() {
  if (clearHistoryConfirmTimer !== undefined) {
    window.clearTimeout(clearHistoryConfirmTimer);
    clearHistoryConfirmTimer = undefined;
  }
  btnHistoryClear.textContent = "Clear History";
  btnHistoryClear.classList.remove("btn-danger-confirm");
}

function updateActiveProfilePill() {
  const active = appConfig?.active_profile ?? "";
  activeProfilePillEl.hidden = !active;
  activeProfilePillEl.replaceChildren(...(appConfig?.profiles ?? []).map((p) => new Option(p.name, p.name)));
  activeProfilePillEl.value = active;
}

function updateActiveProviderPill() {
  const options = providers.map((p) => new Option(p.display_name, p.id));
  // Not loaded yet, or its file is missing.
  if (!providers.some((p) => p.id === activeProviderId)) {
    options.unshift(new Option(activeProviderId || "None", activeProviderId));
  }
  activeProviderPillEl.replaceChildren(...options);
  activeProviderPillEl.value = activeProviderId;
}

async function activateProvider(id: string) {
  // Otherwise an edited API key on screen would not be the one in use.
  await saveProviderDraft(id);
  await invoke("set_active_provider", { id });
  activeProviderId = id;
  appConfig = await invoke<AppConfig>("get_config");
  await loadProviders();
}

activeProviderPillEl.addEventListener("change", async () => {
  const id = activeProviderPillEl.value;
  setInlineStatus(topbarStatusEl, "");
  try {
    await activateProvider(id);
    showActiveProvider();
    // The active profile now uses this provider.
    await loadProfiles();
  } catch (err) {
    updateActiveProviderPill();
    setInlineStatus(topbarStatusEl, String(err), "err");
  }
});

activeProfilePillEl.addEventListener("change", async () => {
  const name = activeProfilePillEl.value;
  setInlineStatus(topbarStatusEl, "");
  try {
    // Switching reloads the provider settings, which would drop unsaved edits.
    for (const id of Array.from(providerDrafts.keys())) await saveProviderDraft(id);
    // "config://changed" then refreshes the window.
    await invoke("switch_profile", { name });
  } catch (err) {
    updateActiveProfilePill();
    setInlineStatus(topbarStatusEl, String(err), "err");
  }
});

async function loadInitialConfig() {
  try {
    const [prefs, cfg] = await Promise.all([
      invoke<OverlayPrefs>("get_overlay_prefs"),
      invoke<AppConfig>("get_config"),
    ]);
    appConfig = cfg;
    activeProviderId = cfg.active_provider || prefs.active_provider;
    updateActiveProviderPill();
    updateActiveProfilePill();

    if (opacityRangeEl) {
      opacityRangeEl.value = String(cfg.overlay_opacity);
    }
    if (opacityValueEl) {
      opacityValueEl.textContent = `${cfg.overlay_opacity}%`;
    }
    if (dataDirPathEl) {
      dataDirPathEl.textContent = prefs.data_dir;
    }
  } catch (err) {
    console.error("Failed to load config:", err);
  }
}

async function loadProviders() {
  try {
    providers = await invoke<ProviderSummary[]>("list_providers");
    if (!providers.some((p) => p.id === selectedProviderId)) {
      selectedProviderId = (providers.find((p) => p.active) ?? providers[0])?.id ?? "";
    }
    updateActiveProviderPill();
    renderProviderSidebar();
    await renderProviderDetail();
    updateVocabCapIndicator();
  } catch (err) {
    console.error("Failed to load providers:", err);
  }
}

function showActiveProvider() {
  if (selectedProviderId === activeProviderId || !providers.some((p) => p.id === activeProviderId)) return;
  selectedProviderId = activeProviderId;
  renderProviderSidebar();
  void renderProviderDetail();
}

function renderProviderSidebar() {
  const listEl = document.getElementById("provider-list")!;
  const cards = providers.map((p) => {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = `provider-card${p.id === selectedProviderId ? " selected" : ""}`;
    btn.dataset.key = p.id;
    if (p.id === selectedProviderId) btn.setAttribute("aria-current", "true");
    btn.innerHTML = `
      <div class="provider-card-head">
        <span class="provider-card-title">${escapeHtml(p.display_name)}</span>
        ${p.active ? `<span class="status-pill live">Active</span>` : ""}
      </div>
    `;
    btn.addEventListener("click", () => {
      selectedProviderId = p.id;
      renderProviderSidebar();
      void renderProviderDetail();
    });
    return btn;
  });
  replaceKeepingFocus(listEl, ...cards);
}

async function renderProviderDetail() {
  const seq = ++detailRenderSeq;
  const detailEl = document.getElementById("provider-detail")!;
  const provider = providers.find((p) => p.id === selectedProviderId);
  if (!provider) {
    detailEl.innerHTML = `<p style="color: var(--text-secondary);">No provider manifests found in providers/ folder.</p>`;
    return;
  }

  let loaded: ProviderSettings;
  try {
    loaded = await invoke<ProviderSettings>("get_provider_settings", { id: provider.id });
  } catch (err) {
    console.error("Failed to load provider settings:", err);
    if (seq === detailRenderSeq) {
      detailEl.textContent = `Error: ${String(err)}`;
    }
    return;
  }
  // A newer selection was made while waiting.
  if (seq !== detailRenderSeq) return;

  const values = { ...loaded.values, ...providerDrafts.get(provider.id) };
  const vocabNote =
    provider.vocabulary_supported && provider.vocabulary_max_terms > 0
      ? `Vocabulary: up to ${provider.vocabulary_max_terms} terms`
      : "No custom vocabulary";

  const focusedId = detailEl.contains(document.activeElement) ? document.activeElement!.id : null;
  const sameProvider = detailEl.dataset.provider === provider.id;
  detailEl.dataset.provider = provider.id;
  if (!sameProvider) announce("");
  detailEl.innerHTML = `
    <div class="provider-header">
      <div>
        <h2 style="font-size:16px; margin-bottom:4px;">${escapeHtml(provider.display_name)}</h2>
        <p style="color:var(--text-secondary); font-size:12px;">${escapeHtml(provider.description ?? "")}</p>
      </div>
      <span class="status-pill vocab-badge">${escapeHtml(vocabNote)}</span>
    </div>
    <p id="provider-languages" class="field-help" style="margin:-8px 0 14px;"></p>
    <div id="dynamic-fields"></div>
    <div class="provider-actions">
      <button type="button" id="btn-provider-save" class="btn btn-primary">Save Provider</button>
      <button type="button" id="btn-provider-activate" class="btn btn-secondary" ${provider.active ? "disabled" : ""}>
        ${provider.active ? "Active Provider" : "Set as Active"}
      </button>
      <button type="button" id="btn-provider-test" class="btn btn-secondary">Test Connection</button>
      <span id="provider-status" class="inline-status"></span>
    </div>
  `;

  void showLanguageSupport(provider.id);

  const fieldsEl = detailEl.querySelector<HTMLElement>("#dynamic-fields")!;
  for (const field of provider.fields) {
    fieldsEl.appendChild(
      renderField(field, values[field.key], (value) => {
        const draft = providerDrafts.get(provider.id) ?? {};
        draft[field.key] = value;
        providerDrafts.set(provider.id, draft);
        // Not again on every key press.
        if (providerStatusEl()?.textContent !== "Unsaved changes") setProviderStatus(provider.id, "Unsaved changes");
      }),
    );
  }

  // The panel was replaced. After Set as Active that button is disabled.
  if (focusedId !== null && !sameProvider) {
    // A profile was switched. What is being typed must not end up in a field of the other provider.
    document.querySelector<HTMLElement>("#provider-list [aria-current]")?.focus();
  } else if (focusedId !== null) {
    const next = focusedId === "btn-provider-activate" && provider.active ? "btn-provider-save" : focusedId;
    // Otherwise the heading: a key meant for something else must not press a button.
    const heading = detailEl.querySelector<HTMLElement>("h2")!;
    heading.tabIndex = -1;
    ((next && document.getElementById(next)) || heading).focus();
  }

  if (loaded.secret_error) {
    setProviderStatus(provider.id, `Could not read stored secret: ${loaded.secret_error}`, "err");
  } else if (providerDrafts.has(provider.id)) {
    setProviderStatus(provider.id, "Unsaved changes");
  }

  const testBtn = detailEl.querySelector<HTMLButtonElement>("#btn-provider-test")!;
  testBtn.addEventListener("click", async () => {
    testBtn.disabled = true;
    setProviderStatus(provider.id, "Connecting...");
    try {
      // Tests what is on screen, saved or not.
      await invoke("test_provider_connection", {
        id: provider.id,
        draftValues: providerDrafts.get(provider.id) ?? {},
      });
      setProviderStatus(provider.id, "Connection OK", "ok");
    } catch (err) {
      setProviderStatus(provider.id, String(err), "err");
    } finally {
      enableAgain(testBtn);
    }
  });

  detailEl.querySelector("#btn-provider-save")!.addEventListener("click", async () => {
    try {
      await saveProviderDraft(provider.id);
      await loadProviders();
      setProviderStatus(provider.id, "Saved", "ok");
    } catch (err) {
      console.error("Failed to save provider settings:", err);
      setProviderStatus(provider.id, `Error: ${String(err)}`, "err");
    }
  });

  detailEl.querySelector("#btn-provider-activate")!.addEventListener("click", async () => {
    try {
      await activateProvider(provider.id);
    } catch (err) {
      console.error("Failed to set active provider:", err);
      setProviderStatus(provider.id, `Error: ${String(err)}`, "err");
    }
  });
}

/** "Lithuanian: Strong - English: Supported", for the user's own languages. */
async function showLanguageSupport(id: string) {
  const overview = await fetchOverview().catch(() => null);
  const provider = overview?.providers.find((p) => p.id === id);
  const el = document.getElementById("provider-languages");
  if (!overview || !provider || !el || selectedProviderId !== id) return;
  el.textContent = overview.languages
    .map((code) => `${languageName(code)}: ${LEVEL_NAMES[provider.levels[code]]}`)
    .join("  -  ");
}

function providerStatusEl(): HTMLElement | null {
  return document.getElementById("provider-status");
}

/**
 * The result of a slow test or save may arrive when another provider is on screen; then it is dropped.
 * The element is new after every save, so screen readers get the message from one that stays.
 */
function setProviderStatus(id: string, message: string, kind: "ok" | "err" | "" = "") {
  if (id !== selectedProviderId) return;
  setInlineStatus(providerStatusEl(), message, kind);
  announce(message);
}

let announceTimer: number | undefined;

function announce(message: string) {
  const announcer = document.getElementById("announcer")!;
  // Emptied first, so that the same message is read out again.
  announcer.textContent = "";
  window.clearTimeout(announceTimer);
  announceTimer = window.setTimeout(() => (announcer.textContent = message), 50);
}

async function saveProviderDraft(id: string) {
  const values = providerDrafts.get(id);
  if (!values) return;
  await invoke("save_provider_settings", { id, values });
  providerDrafts.delete(id);
  appConfig = await invoke<AppConfig>("get_config");
}

function renderField(
  field: ProviderField,
  value: unknown,
  onChange: (value: unknown) => void,
): HTMLElement {
  const group = document.createElement("div");
  group.className = "field-group";
  const id = `f-${field.key}`;

  const label = document.createElement("label");
  label.className = "field-label";
  label.htmlFor = id;
  label.textContent = field.required ? `${field.label} *` : field.label;

  const text = value === undefined || value === null ? "" : String(value);

  if (field.type === "bool") {
    const input = document.createElement("input");
    input.type = "checkbox";
    input.id = id;
    input.checked = value === true;
    input.addEventListener("change", () => onChange(input.checked));
    label.className = "field-check";
    label.textContent = "";
    label.append(input, field.label);
    group.append(label);
  } else if (field.type === "multi_select") {
    const selected = new Set(Array.isArray(value) ? value.map(String) : []);
    const chips = document.createElement("div");
    chips.className = "chip-row";
    chips.id = id;
    // A label can only name a single control.
    label.removeAttribute("for");
    label.id = `${id}-label`;
    chips.setAttribute("role", "group");
    chips.setAttribute("aria-labelledby", label.id);
    for (const option of field.options ?? []) {
      const val = typeof option === "string" ? option : option.value;
      const chip = document.createElement("button");
      chip.type = "button";
      chip.id = `${id}-option-${val}`;
      chip.textContent = typeof option === "string" ? option : option.label;
      const paint = () => {
        chip.className = `chip${selected.has(val) ? " on" : ""}`;
        chip.setAttribute("aria-pressed", String(selected.has(val)));
      };
      paint();
      chip.addEventListener("click", () => {
        if (!selected.delete(val)) selected.add(val);
        paint();
        onChange(Array.from(selected));
      });
      chips.appendChild(chip);
    }
    group.append(label, chips);
  } else if (field.type === "select") {
    const select = document.createElement("select");
    select.id = id;
    for (const option of field.options ?? []) {
      const val = typeof option === "string" ? option : option.value;
      const txt = typeof option === "string" ? option : option.label;
      select.add(new Option(txt, val));
    }
    // Keep a stored value the manifest no longer lists, so the UI shows what is really saved.
    if (text && !Array.from(select.options).some((o) => o.value === text)) {
      select.add(new Option(`${text} (not in manifest)`, text));
    }
    select.value = text;
    select.addEventListener("change", () => onChange(select.value));
    group.append(label, select);
  } else if (field.type === "textarea") {
    const area = document.createElement("textarea");
    area.id = id;
    area.placeholder = field.placeholder ?? "";
    area.value = text;
    area.addEventListener("input", () => onChange(area.value));
    group.append(label, area);
  } else {
    const input = document.createElement("input");
    input.id = id;
    input.type =
      field.type === "secret" ? "password" : field.type === "number" ? "number" : "text";
    input.placeholder = field.placeholder ?? "";
    input.value = text;
    if (field.type === "number") {
      if (field.min !== undefined && field.min !== null) input.min = String(field.min);
      if (field.max !== undefined && field.max !== null) input.max = String(field.max);
      input.addEventListener("input", () =>
        onChange(input.value === "" ? null : Math.round(Number(input.value))),
      );
    } else {
      input.addEventListener("input", () => onChange(input.value));
    }

    if (field.type === "secret") {
      input.autocomplete = "off";
      input.spellcheck = false;
      const toggle = document.createElement("button");
      toggle.type = "button";
      toggle.id = `${id}-show`;
      toggle.className = "btn btn-secondary";
      toggle.textContent = "Show";
      toggle.setAttribute("aria-label", `Show ${field.label}`);
      toggle.addEventListener("click", () => {
        const hidden = input.type === "password";
        input.type = hidden ? "text" : "password";
        toggle.textContent = hidden ? "Hide" : "Show";
        toggle.setAttribute("aria-label", `${toggle.textContent} ${field.label}`);
      });
      const row = document.createElement("div");
      row.className = "secret-row";
      row.append(input, toggle);
      group.append(label, row);
    } else {
      group.append(label, input);
    }
  }

  if (field.help) {
    const help = document.createElement("p");
    help.className = "field-help";
    help.textContent = field.help;
    help.id = `${id}-help`;
    group.querySelector(`[id="${id}"]`)?.setAttribute("aria-describedby", help.id);
    group.appendChild(help);
  }
  return group;
}

/* =========================== Vocabulary Tab =========================== */

function getActiveProvider(): ProviderSummary | undefined {
  return providers.find((p) => p.id === activeProviderId);
}

function updateVocabEditorHeader() {
  if (!selectedVocabName) {
    vocabEditorTitleEl.textContent = "Select a vocabulary file";
    vocabEditorCountEl.textContent = "";
    return;
  }
  vocabEditorTitleEl.textContent = vocabDirty ? `${selectedVocabName} *` : selectedVocabName;
  const count = parseVocabTerms(vocabEditorEl.value).length;
  vocabEditorCountEl.textContent = `${count} term${count === 1 ? "" : "s"}`;
}

function updateVocabCapIndicator() {
  const activeFiles = vocabFiles.filter((f) => f.active);
  const seen = new Set<string>();
  let fallbackSum = 0;
  let allCached = true;

  for (const file of activeFiles) {
    fallbackSum += file.term_count;
    const raw =
      file.name === selectedVocabName ? vocabEditorEl.value : vocabContentCache.get(file.name);
    if (raw === undefined) {
      allCached = false;
      continue;
    }
    for (const term of parseVocabTerms(raw)) {
      seen.add(term.toLowerCase());
    }
  }

  const totalActiveTerms = allCached ? seen.size : fallbackSum;
  const activeProvider = getActiveProvider();
  vocabCapPillEl.classList.remove("live", "warn");

  if (!activeProvider) {
    vocabCapPillEl.textContent = `${totalActiveTerms} active terms`;
    return;
  }
  if (!activeProvider.vocabulary_supported || activeProvider.vocabulary_max_terms <= 0) {
    vocabCapPillEl.textContent = `${activeProvider.display_name}: vocab unsupported`;
    return;
  }

  const maxTerms = activeProvider.vocabulary_max_terms;
  vocabCapPillEl.textContent = `${totalActiveTerms} / ${maxTerms} terms (${activeProvider.display_name})`;
  if (totalActiveTerms > maxTerms) {
    vocabCapPillEl.classList.add("warn");
  } else if (totalActiveTerms > 0) {
    vocabCapPillEl.classList.add("live");
  }
}

async function warmActiveVocabCache() {
  const missing = vocabFiles.filter((f) => f.active && !vocabContentCache.has(f.name));
  await Promise.all(
    missing.map(async (file) => {
      try {
        const content = await invoke<string>("read_vocab_file", { name: file.name });
        vocabContentCache.set(file.name, content);
      } catch (err) {
        console.error(`Failed to read vocab file ${file.name}:`, err);
      }
    }),
  );
  updateVocabCapIndicator();
}

function setVocabEditorEnabled(enabled: boolean) {
  vocabEditorEl.disabled = !enabled;
  btnVocabSave.disabled = !enabled;
  btnVocabOpen.disabled = !enabled;
  btnVocabExport.disabled = !enabled;
  btnVocabDelete.disabled = !enabled;
}

function renderVocabList() {
  if (vocabFiles.length === 0) {
    vocabFileListEl.innerHTML = `<p style="padding:10px; font-size:12px; color:var(--text-muted);">No files yet. Click + New or Import.</p>`;
    return;
  }

  renderFileList(vocabFileListEl, vocabFiles, {
    selected: selectedVocabName,
    unit: ["term", "terms"],
    onSelect: (name) => void selectVocabFile(name),
    onToggle: (name, active) => void toggleVocabActive(name, active),
  });
}

async function toggleVocabActive(name: string, active: boolean) {
  try {
    appConfig = await invoke<AppConfig>("get_config");
    const next = new Set(appConfig.active_vocabularies.filter((v) => v.toLowerCase() !== name.toLowerCase()));
    if (active) {
      next.add(name);
    }
    appConfig = await invoke<AppConfig>("update_behaviour", {
      patch: { active_vocabularies: Array.from(next) },
    });
    vocabFiles = vocabFiles.map((f) => (f.name === name ? { ...f, active } : f));
    updateVocabCapIndicator();
    if (active && !vocabContentCache.has(name)) {
      void warmActiveVocabCache();
    }
    setInlineStatus(vocabStatusEl, active ? `Enabled ${name}` : `Disabled ${name}`, "ok");
  } catch (err) {
    console.error("Failed to toggle vocabulary:", err);
    setInlineStatus(vocabStatusEl, `Error: ${String(err)}`, "err");
    await loadVocabFiles();
  }
}

async function selectVocabFile(name: string) {
  // As in Templates, edits are saved when another file is opened.
  if (vocabDirty && name !== selectedVocabName && !(await saveCurrentVocabFile())) return;
  resetDeleteVocabConfirm();
  try {
    const content = (await invoke<string>("read_vocab_file", { name })).replace(/\r\n/g, "\n");
    vocabContentCache.set(name, content);
    // Setting the same text again would move the cursor.
    if (vocabEditorEl.value !== content) vocabEditorEl.value = content;
    // Only now, so that the name always belongs to the text in the editor.
    selectedVocabName = name;
    vocabDirty = false;
    renderVocabList();
    setVocabEditorEnabled(true);
    updateVocabEditorHeader();
    updateVocabCapIndicator();
    setInlineStatus(vocabStatusEl, "");
  } catch (err) {
    console.error("Failed to read vocab file:", err);
    setInlineStatus(vocabStatusEl, `Error: ${String(err)}`, "err");
  }
}

async function loadVocabFiles(preferName?: string) {
  if (vocabDirty && preferName && preferName !== selectedVocabName && !(await saveCurrentVocabFile())) return;
  try {
    vocabFiles = await invoke<FileInfo[]>("list_vocab_files");
    const target = preferName || selectedVocabName;
    const targetExists = vocabFiles.some((f) => f.name === target);

    if (targetExists) {
      selectedVocabName = target;
    } else if (vocabFiles.length > 0) {
      // The open file is gone; its text must not end up in another one.
      selectedVocabName = vocabFiles[0].name;
      vocabDirty = false;
    } else {
      selectedVocabName = "";
      vocabEditorEl.value = "";
      vocabDirty = false;
      setVocabEditorEnabled(false);
    }

    renderVocabList();
    updateVocabCapIndicator();
    void warmActiveVocabCache();

    if (selectedVocabName && (preferName || !vocabDirty)) {
      await selectVocabFile(selectedVocabName);
    } else {
      updateVocabEditorHeader();
    }
  } catch (err) {
    console.error("Failed to list vocab files:", err);
    setInlineStatus(vocabStatusEl, `Error: ${String(err)}`, "err");
  }
}

async function saveCurrentVocabFile(): Promise<boolean> {
  if (!selectedVocabName) return false;
  const content = vocabEditorEl.value;
  try {
    const count = await invoke<number>("save_vocab_file", {
      name: selectedVocabName,
      content,
    });
    vocabContentCache.set(selectedVocabName, content);
    vocabDirty = false;
    vocabFiles = vocabFiles.map((f) =>
      f.name === selectedVocabName ? { ...f, term_count: count } : f,
    );
    renderVocabList();
    updateVocabEditorHeader();
    updateVocabCapIndicator();
    setInlineStatus(vocabStatusEl, `Saved (${count} terms)`, "ok");
    return true;
  } catch (err) {
    console.error("Failed to save vocab file:", err);
    setInlineStatus(vocabStatusEl, `Error: ${String(err)}`, "err");
    return false;
  }
}

vocabEditorEl.addEventListener("input", () => {
  if (!selectedVocabName) return;
  vocabDirty = true;
  updateVocabEditorHeader();
  updateVocabCapIndicator();
});

vocabEditorEl.addEventListener("keydown", (e) => {
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "s") {
    e.preventDefault();
    void saveCurrentVocabFile();
  }
});

btnVocabSave.addEventListener("click", () => {
  void saveCurrentVocabFile();
});

btnVocabOpen.addEventListener("click", async () => {
  // The other editor must start from what is shown here.
  if (vocabDirty && !(await saveCurrentVocabFile())) return;
  invoke("open_vocab_file", { name: selectedVocabName }).catch((err) =>
    setInlineStatus(vocabStatusEl, String(err), "err"),
  );
});

// Shows what was changed in another editor; unsaved edits here are kept.
window.addEventListener("focus", () => {
  const isOpen = (tab: string) => document.getElementById(`tab-${tab}`)!.classList.contains("active");
  if (isOpen("vocabulary") && !vocabDirty) void loadVocabFiles();
  if (isOpen("replacements")) void loadReplacements();
});

btnVocabExport.addEventListener("click", async () => {
  if (!selectedVocabName) return;
  try {
    const path = await invoke<string>("export_vocab_file", { name: selectedVocabName });
    setInlineStatus(vocabStatusEl, `Exported to ${path}`, "ok");
  } catch (err) {
    console.error("Failed to export vocab file:", err);
    setInlineStatus(vocabStatusEl, `Error: ${String(err)}`, "err");
  }
});

btnVocabDelete.addEventListener("click", async () => {
  if (!selectedVocabName) return;
  if (!btnVocabDelete.classList.contains("btn-danger-confirm")) {
    btnVocabDelete.textContent = "Confirm Delete";
    btnVocabDelete.classList.add("btn-danger-confirm");
    deleteVocabConfirmTimer = window.setTimeout(resetDeleteVocabConfirm, 3000);
    return;
  }

  const nameToDelete = selectedVocabName;
  resetDeleteVocabConfirm();
  try {
    await invoke("delete_vocab_file", { name: nameToDelete });
    vocabContentCache.delete(nameToDelete);
    if (appConfig) {
      appConfig.active_vocabularies = appConfig.active_vocabularies.filter(
        (v) => v.toLowerCase() !== nameToDelete.toLowerCase(),
      );
    }
    selectedVocabName = "";
    vocabDirty = false;
    await loadVocabFiles();
    setInlineStatus(vocabStatusEl, `Deleted ${nameToDelete}`, "ok");
  } catch (err) {
    console.error("Failed to delete vocab file:", err);
    setInlineStatus(vocabStatusEl, `Error: ${String(err)}`, "err");
  }
});

document.getElementById("btn-vocab-new")?.addEventListener("click", () => {
  vocabNewFormEl.classList.add("open");
  vocabNewNameEl.value = "";
  vocabNewNameEl.focus();
});

function cancelNewVocab() {
  vocabNewFormEl.classList.remove("open");
  document.getElementById("btn-vocab-new")!.focus();
}

document.getElementById("btn-vocab-create-cancel")?.addEventListener("click", cancelNewVocab);

async function createVocabFromForm() {
  const rawName = vocabNewNameEl.value.trim();
  if (!rawName) return;
  try {
    const created = await invoke<FileInfo>("create_vocab_file", { name: rawName });
    vocabNewFormEl.classList.remove("open");
    if (appConfig && !appConfig.active_vocabularies.includes(created.name)) {
      appConfig.active_vocabularies.push(created.name);
    }
    await loadVocabFiles(created.name);
    setInlineStatus(vocabStatusEl, `Created ${created.name}`, "ok");
    vocabEditorEl.focus();
  } catch (err) {
    console.error("Failed to create vocab file:", err);
    setInlineStatus(vocabStatusEl, `Error: ${String(err)}`, "err");
  }
}

document.getElementById("btn-vocab-create-confirm")?.addEventListener("click", () => {
  void createVocabFromForm();
});

vocabNewNameEl.addEventListener("keydown", (e) => {
  if (e.key === "Enter") {
    e.preventDefault();
    void createVocabFromForm();
  } else if (e.key === "Escape") {
    cancelNewVocab();
  }
});

document.getElementById("btn-vocab-import")?.addEventListener("click", () => {
  vocabImportInputEl.value = "";
  vocabImportInputEl.click();
});

vocabImportInputEl.addEventListener("change", async () => {
  const file = vocabImportInputEl.files?.[0];
  if (!file) return;
  try {
    const content = await file.text();
    const imported = await invoke<FileInfo>("import_vocab_file", {
      name: file.name,
      content,
    });
    vocabContentCache.set(imported.name, content);
    if (appConfig && !appConfig.active_vocabularies.includes(imported.name)) {
      appConfig.active_vocabularies.push(imported.name);
    }
    await loadVocabFiles(imported.name);
    setInlineStatus(vocabStatusEl, `Imported ${imported.name} (${imported.term_count} terms)`, "ok");
  } catch (err) {
    console.error("Failed to import vocab file:", err);
    setInlineStatus(vocabStatusEl, `Error: ${String(err)}`, "err");
  }
});

document.getElementById("btn-vocab-folder")?.addEventListener("click", () => openFolder("vocabularies"));

/* =========================== Microphone Tab =========================== */

const micDeviceEl = document.getElementById("mic-device") as HTMLSelectElement;
const micStatusEl = document.getElementById("mic-status") as HTMLElement;
const micMeterEl = document.getElementById("mic-meter") as HTMLElement;
const micMeterFillEl = document.getElementById("mic-meter-fill") as HTMLElement;
const btnMicTest = document.getElementById("btn-mic-test") as HTMLButtonElement;
const btnMicPlay = document.getElementById("btn-mic-play") as HTMLButtonElement;

let micTesting = false;
let micSample: HTMLAudioElement | null = null;

function setMicSample(wavBase64: string) {
  micSample?.pause();
  micSample = wavBase64 ? new Audio(`data:audio/wav;base64,${wavBase64}`) : null;
  micSample?.addEventListener("ended", () => (btnMicPlay.textContent = "Play Sample"));
  btnMicPlay.textContent = "Play Sample";
  btnMicPlay.disabled = !micSample;
}

btnMicPlay.addEventListener("click", async () => {
  if (!micSample) return;
  if (!micSample.paused) {
    micSample.pause();
    btnMicPlay.textContent = "Play Sample";
    return;
  }
  micSample.currentTime = 0;
  try {
    await micSample.play();
    btnMicPlay.textContent = "Stop";
  } catch (err) {
    setInlineStatus(micStatusEl, `Could not play the sample: ${String(err)}`, "err");
  }
});

function setMicLevel(level: number) {
  micMeterFillEl.style.width = `${level}%`;
  micMeterEl.setAttribute("aria-valuenow", String(level));
}

async function loadDevices() {
  try {
    const found = await fillDevices(micDeviceEl);
    setInlineStatus(micStatusEl, found ? "" : "No microphones found", found ? "" : "err");
  } catch (err) {
    console.error("Failed to list microphones:", err);
    setInlineStatus(micStatusEl, `Error: ${String(err)}`, "err");
  }
}

micDeviceEl.addEventListener("change", async () => {
  try {
    appConfig = await saveDevice<AppConfig>(micDeviceEl);
    setMicLevel(0);
    setMicSample("");
    setInlineStatus(micStatusEl, "Microphone saved", "ok");
  } catch (err) {
    console.error("Failed to save microphone:", err);
    setInlineStatus(micStatusEl, `Error: ${String(err)}`, "err");
  }
});

document.getElementById("btn-mic-refresh")?.addEventListener("click", () => {
  void loadDevices();
});

btnMicTest.addEventListener("click", async () => {
  const { name, hostapi } = chosenDevice(micDeviceEl);
  micTesting = true;
  btnMicTest.disabled = true;
  setMicLevel(0);
  setMicSample("");
  setInlineStatus(micStatusEl, "Recording 5 seconds... speak now");
  try {
    const { peak, wav } = await invoke<{ peak: number; wav: string }>("test_microphone", {
      deviceName: name,
      hostapi,
    });
    micTesting = false;
    setMicLevel(peak);
    setMicSample(wav);
    setInlineStatus(
      micStatusEl,
      peak < 2 ? `Peak ${peak}% - no signal, check the device or mute switch` : `Peak ${peak}%`,
      peak < 2 ? "err" : "ok",
    );
  } catch (err) {
    console.error("Microphone test failed:", err);
    setMicLevel(0);
    setInlineStatus(micStatusEl, `Error: ${String(err)}`, "err");
  } finally {
    micTesting = false;
    enableAgain(btnMicTest);
  }
});

listen<number>("audio://level", (e) => {
  if (micTesting) setMicLevel(e.payload);
});

/* =========================== History Tab =========================== */

async function copyText(text: string, statusEl: HTMLElement, card: HTMLElement) {
  try {
    await invoke("copy_text", { text });
    card.classList.remove("copied");
    void card.offsetWidth; // Lets the same entry blink again.
    card.classList.add("copied");
    setInlineStatus(statusEl, "Copied to clipboard", "ok");
  } catch (err) {
    console.error("Clipboard copy failed:", err);
    setInlineStatus(statusEl, `Copy failed: ${String(err)}`, "err");
  }
}

/** Elsewhere the app cannot tell which window gets focus once Settings is hidden. */
const CAN_INSERT = /Windows/.test(navigator.userAgent);

function renderHistoryList() {
  const query = historySearchEl.value.trim().toLowerCase();
  const filtered = query
    ? historyEntries.filter(
        (e) =>
          e.text.toLowerCase().includes(query) ||
          e.provider.toLowerCase().includes(query) ||
          e.time.toLowerCase().includes(query),
      )
    : historyEntries;

  historyCountPillEl.textContent = `${historyEntries.length} / ${HISTORY_LIMIT}`;
  historyListEl.innerHTML = "";

  if (historyEntries.length === 0) {
    historyListEl.innerHTML = `<p style="padding:12px; color:var(--text-muted);">No dictations recorded yet.</p>`;
    return;
  }

  if (filtered.length === 0) {
    historyListEl.innerHTML = `<p style="padding:12px; color:var(--text-muted);">No entries match "${escapeHtml(historySearchEl.value.trim())}".</p>`;
    return;
  }

  for (const entry of filtered) {
    const card = document.createElement("div");
    card.className = "history-entry";
    card.dataset.tooltip = "Double-click to copy";

    const meta = document.createElement("div");
    meta.className = "history-entry-meta";

    const leftMeta = document.createElement("div");
    leftMeta.style.display = "flex";
    leftMeta.style.alignItems = "center";
    leftMeta.style.gap = "8px";

    const timeEl = document.createElement("span");
    timeEl.className = "history-entry-time";
    timeEl.textContent = entry.time;

    const badgeEl = document.createElement("span");
    badgeEl.className = "status-pill";
    badgeEl.textContent = entry.provider;

    leftMeta.appendChild(timeEl);
    leftMeta.appendChild(badgeEl);
    if (entry.status !== "inserted") {
      const statusEl = document.createElement("span");
      statusEl.className = "status-pill warn";
      statusEl.textContent = entry.status === "discarded" ? "Discarded" : "Not inserted";
      leftMeta.appendChild(statusEl);
    }

    const copyBtn = document.createElement("button");
    copyBtn.className = "btn btn-ghost";
    copyBtn.style.padding = "3px 8px";
    copyBtn.style.fontSize = "11.5px";
    copyBtn.textContent = "Copy";
    copyBtn.setAttribute("aria-label", `Copy dictation from ${entry.time}`);
    copyBtn.addEventListener("click", (e) => {
      e.stopPropagation();
      void copyText(entry.text, historyStatusEl, card);
    });

    meta.appendChild(leftMeta);
    const actions = document.createElement("div");
    if (CAN_INSERT) {
      const insertBtn = document.createElement("button");
      insertBtn.className = "btn btn-ghost";
      insertBtn.style.padding = "3px 8px";
      insertBtn.style.fontSize = "11.5px";
      insertBtn.textContent = "Insert";
      insertBtn.setAttribute("aria-label", `Insert dictation from ${entry.time}`);
      insertBtn.dataset.tooltip = "Hide Settings and insert into the previous window";
      insertBtn.addEventListener("click", (e) => {
        e.stopPropagation();
        invoke("insert_from_history", { text: entry.text }).catch((err) =>
          setInlineStatus(historyStatusEl, String(err), "err"),
        );
      });
      actions.appendChild(insertBtn);
    }
    const wordBtn = document.createElement("button");
    wordBtn.className = "btn btn-ghost";
    wordBtn.style.padding = "3px 8px";
    wordBtn.style.fontSize = "11.5px";
    wordBtn.textContent = "Add Word";
    wordBtn.setAttribute("aria-label", `Add word from dictation from ${entry.time} to a vocabulary, or correct it`);
    wordBtn.addEventListener("click", () => void openForText(entry.text, wordBtn));
    // A double-click on the card copies the text.
    wordBtn.addEventListener("dblclick", (e) => e.stopPropagation());
    actions.appendChild(wordBtn);
    actions.appendChild(copyBtn);
    meta.appendChild(actions);

    const body = document.createElement("div");
    body.className = "history-entry-text";
    body.textContent = entry.text;

    card.appendChild(meta);
    body.dataset.word = "";
    card.appendChild(body);
    card.addEventListener("dblclick", () => {
      window.getSelection()?.removeAllRanges();
      void copyText(entry.text, historyStatusEl, card);
    });

    historyListEl.appendChild(card);
  }
}

async function loadHistory() {
  try {
    historyEntries = await invoke<HistoryEntry[]>("get_history");
    renderHistoryList();
  } catch (err) {
    console.error("Failed to load history:", err);
    setInlineStatus(historyStatusEl, `Error: ${String(err)}`, "err");
  }
}

historySearchEl.addEventListener("input", renderHistoryList);

document.getElementById("btn-history-refresh")?.addEventListener("click", () => {
  setInlineStatus(historyStatusEl, "");
  void loadHistory();
});

btnHistoryClear.addEventListener("click", async () => {
  if (!btnHistoryClear.classList.contains("btn-danger-confirm")) {
    btnHistoryClear.textContent = "Confirm Clear";
    btnHistoryClear.classList.add("btn-danger-confirm");
    clearHistoryConfirmTimer = window.setTimeout(resetClearHistoryConfirm, 3000);
    return;
  }

  resetClearHistoryConfirm();
  try {
    await invoke("clear_history");
    historyEntries = [];
    renderHistoryList();
    setInlineStatus(historyStatusEl, "History cleared", "ok");
  } catch (err) {
    console.error("Failed to clear history:", err);
    setInlineStatus(historyStatusEl, `Error: ${String(err)}`, "err");
  }
});

/* =========================== Hotkeys Tab =========================== */

const hotkeyListEl = document.getElementById("hotkey-list") as HTMLElement;
const hotkeyStatusEl = document.getElementById("hotkey-status") as HTMLElement;

const HOTKEY_ACTIONS: Array<[keyof HotkeyConfig, string]> = [
  ["toggle", "Start / commit dictation"],
  ["commit", "Commit and insert"],
  ["discard", "Discard"],
  ["reinsert", "Insert last dictation again"],
  ["settings", "Open Settings"],
  ["history", "Open History"],
  ["quit", "Quit"],
  ["hold", "Hold to talk (also foot pedal)"],
  ["next_profile", "Next profile"],
];

let capturing: keyof HotkeyConfig | null = null;
/** The last key pressed while capturing, until another key is pressed. */
let capturedCode = "";

function renderHotkeys() {
  const rows = HOTKEY_ACTIONS.map(([action, label]) => {
    const row = document.createElement("div");
    row.className = "hotkey-row";
    const name = document.createElement("span");
    name.textContent = label;
    name.id = `hotkey-label-${action}`;
    const button = document.createElement("button");
    button.type = "button";
    button.id = `hotkey-${action}`;
    button.dataset.key = action;
    // The action, then the keys.
    button.setAttribute("aria-labelledby", `${name.id} ${button.id}`);
    button.className = `btn btn-secondary${capturing === action ? " capturing" : ""}`;
    button.textContent =
      capturing === action ? "Press keys..." : prettyShortcut(appConfig?.hotkeys[action] ?? "") || "Disabled";
    button.addEventListener("click", async () => {
      capturing = action;
      setInlineStatus(hotkeyStatusEl, "");
      renderHotkeys();
      // Otherwise pressing a bound key would run its action.
      await invoke("suspend_hotkeys").catch(console.error);
    });
    row.append(name, button);
    return row;
  });
  replaceKeepingFocus(hotkeyListEl, ...rows);
}

function showHotkeyErrors(errors: string[], ok: string) {
  setInlineStatus(
    hotkeyStatusEl,
    errors.length ? `Not registered: ${errors.join("; ")}` : ok,
    errors.length ? "err" : "ok",
  );
}

function endCapture() {
  if (!capturing) return;
  capturing = null;
  renderHotkeys();
  invoke("resume_hotkeys").catch(console.error);
}

async function loadHotkeys() {
  try {
    appConfig = await invoke<AppConfig>("get_config");
    renderHotkeys();
    showHotkeyErrors(await invoke<string[]>("get_hotkey_errors"), "");
    const note = await invoke<string | null>("get_hotkey_note");
    document.getElementById("hotkey-note")!.textContent = note ?? "";
  } catch (err) {
    setInlineStatus(hotkeyStatusEl, `Error: ${String(err)}`, "err");
  }
}

async function saveHotkey(action: keyof HotkeyConfig, shortcut: string) {
  if (!appConfig) return;
  const bindings = { ...appConfig.hotkeys, [action]: shortcut };
  capturing = null;
  try {
    const errors = await invoke<string[]>("set_hotkeys", { bindings });
    appConfig = await invoke<AppConfig>("get_config");
    showHotkeyErrors(errors, "Hotkey saved");
  } catch (err) {
    // Rejected before saving: restore the previous registrations.
    await invoke("resume_hotkeys").catch(console.error);
    setInlineStatus(hotkeyStatusEl, String(err), "err");
  }
  renderHotkeys();
}

window.addEventListener("keydown", (e) => {
  // A key that is still held must not become the shortcut, or press the button again.
  if (!e.repeat) capturedCode = "";
  else if (capturing || e.code === capturedCode) {
    e.preventDefault();
    e.stopPropagation();
    return;
  }
  if (!capturing) return;
  e.preventDefault();
  e.stopPropagation();
  capturedCode = e.code;
  if (/^(Control|Shift|Alt|Meta|OS)/.test(e.key)) return;
  const plain = !e.ctrlKey && !e.altKey && !e.metaKey && !e.shiftKey;
  if (e.code === "Escape" && plain) {
    endCapture();
  } else if ((e.code === "Backspace" || e.code === "Delete") && plain) {
    void saveHotkey(capturing, "");
  } else {
    const parts = [
      e.ctrlKey && "Ctrl",
      e.altKey && "Alt",
      e.shiftKey && "Shift",
      e.metaKey && "Super",
      e.code,
    ].filter(Boolean);
    void saveHotkey(capturing, parts.join("+"));
  }
}, true);

window.addEventListener("blur", endCapture);

/* =========================== Behaviour Tab =========================== */

const settingEls = document.querySelectorAll<HTMLInputElement | HTMLSelectElement>("[data-setting]");

/** Shown on every page that has settings saved at once. */
function setBehaviourStatus(message: string, kind: "ok" | "err" | "" = "") {
  document
    .querySelectorAll<HTMLElement>("[data-setting-status]")
    .forEach((el) => setInlineStatus(el, message, kind));
}

function renderBehaviour() {
  if (!appConfig) return;
  const config = appConfig as unknown as Record<string, unknown>;
  for (const el of settingEls) {
    const value = config[el.dataset.setting!];
    if (el instanceof HTMLInputElement && el.type === "checkbox") {
      el.checked = value === true;
    } else {
      el.value = String(value);
    }
  }
  showHistoryModeConfirm(false);
  renderAppRules(appConfig.app_rules);
  renderPreview(appConfig, getActiveProvider()?.display_name ?? activeProviderId);
  document.getElementById("repl-typing-note")!.style.display =
    appConfig.use_clipboard && !appConfig.app_rules.some((r) => r.type_text) ? "none" : "";
  const afterText = document.querySelector<HTMLInputElement>('[data-setting="template_commit_after_text"]');
  if (afterText) afterText.disabled = !appConfig.template_auto_commit;
  // Restoring only applies to pasting.
  const restore = document.querySelector<HTMLInputElement>('[data-setting="restore_clipboard"]');
  if (restore) restore.disabled = !appConfig.use_clipboard;
  const restoreDelay = document.querySelector<HTMLInputElement>('[data-setting="restore_delay_ms"]');
  if (restoreDelay) {
    restoreDelay.disabled = !appConfig.use_clipboard || !appConfig.restore_clipboard;
  }
}

async function loadBehaviour() {
  try {
    appConfig = await invoke<AppConfig>("get_config");
    renderBehaviour();
    launchEl.checked = await invoke<boolean>("get_launch_at_login").catch(() => false);
  } catch (err) {
    setBehaviourStatus(`Error: ${String(err)}`, "err");
  }
}

async function saveSetting(key: string, value: unknown) {
  try {
    appConfig = await invoke<AppConfig>("update_behaviour", { patch: { [key]: value } });
    setBehaviourStatus("Saved", "ok");
  } catch (err) {
    console.error("Failed to change setting:", err);
    setBehaviourStatus(`Error: ${String(err)}`, "err");
  }
  renderBehaviour();
}

const historyModeEl = document.getElementById("history-mode") as HTMLSelectElement;

function showHistoryModeConfirm(show: boolean) {
  document.getElementById("history-mode-confirm")!.style.display = show ? "flex" : "none";
}

const savesToDisk = (mode: string | undefined) => mode === "keep" || mode === "clear_on_exit";

for (const el of settingEls) {
  el.addEventListener("change", async () => {
    const key = el.dataset.setting!;
    if (el === historyModeEl && savesToDisk(appConfig?.history_mode) && !savesToDisk(el.value)) {
      showHistoryModeConfirm(true);
      return;
    }
    if (el instanceof HTMLInputElement && el.type === "number") {
      // An emptied field goes back to the saved value.
      if (el.value.trim() === "" || !Number.isFinite(el.valueAsNumber)) return renderBehaviour();
      return saveSetting(key, Math.max(0, Math.round(el.valueAsNumber)));
    }
    const isCheckbox = el instanceof HTMLInputElement && el.type === "checkbox";
    await saveSetting(key, isCheckbox ? el.checked : el.value);
  });
}

document.getElementById("btn-history-mode-ok")?.addEventListener("click", () => {
  // The question disappears with its buttons.
  historyModeEl.focus();
  void saveSetting("history_mode", historyModeEl.value);
});
document.getElementById("btn-history-mode-cancel")?.addEventListener("click", () => {
  historyModeEl.focus();
  renderBehaviour();
});

/* =========================== Behaviour / Footer =========================== */

let opacityDebounceTimer: number | undefined;

opacityRangeEl?.addEventListener("input", () => {
  const value = Number(opacityRangeEl.value);
  if (opacityValueEl) {
    opacityValueEl.textContent = `${value}%`;
  }
  if (appConfig) {
    appConfig.overlay_opacity = value;
  }
  previewLook({ overlay_opacity: value });
  invoke("preview_overlay_opacity", { opacity: value }).catch(console.error);
  if (opacityDebounceTimer !== undefined) {
    window.clearTimeout(opacityDebounceTimer);
  }
  opacityDebounceTimer = window.setTimeout(() => {
    invoke<number>("set_overlay_opacity", { opacity: value }).catch(console.error);
  }, 700);
});

document.getElementById("btn-overlay-reset")?.addEventListener("click", () => {
  invoke("reset_overlay_position")
    .then(() => setBehaviourStatus("Overlay position reset", "ok"))
    .catch((err) => setBehaviourStatus(`Error: ${String(err)}`, "err"));
});

initAppRules((rules) => void saveSetting("app_rules", rules));

document.getElementById("btn-overlay-design")?.addEventListener("click", () => {
  selectTab("overlay-design");
  document.getElementById("btn-overlay-design-back")!.focus();
});
document.getElementById("btn-overlay-design-back")?.addEventListener("click", () => {
  selectTab("behaviour");
  document.getElementById("btn-overlay-design")!.focus();
});
async function saveLook(patch: Partial<LookConfig>, done: string) {
  try {
    appConfig = await invoke<AppConfig>("update_behaviour", { patch });
    renderBehaviour();
    setBehaviourStatus(done, "ok");
  } catch (err) {
    setBehaviourStatus(String(err), "err");
  }
}

initOverlayDesign((theme) => void saveLook(theme, "Saved"));
document.getElementById("btn-look-reset")?.addEventListener("click", () => {
  // An invalid colour becomes the default.
  const patch = { overlay_font_size: 15, overlay_accent: "", overlay_text_color: "", overlay_background: "" };
  void saveLook(patch, "Look reset");
});
document.getElementById("btn-css-edit")?.addEventListener("click", () => {
  invoke("edit_overlay_css").catch((err) => setBehaviourStatus(String(err), "err"));
});
document.getElementById("btn-css-reload")?.addEventListener("click", () => {
  invoke("reload_overlay_css")
    .then(() => setBehaviourStatus("overlay.css applied", "ok"))
    .catch(console.error);
});

const launchEl = document.getElementById("launch-at-login") as HTMLInputElement;
launchEl.addEventListener("change", async () => {
  try {
    await invoke("set_launch_at_login", { enabled: launchEl.checked });
    setBehaviourStatus("Saved", "ok");
  } catch (err) {
    launchEl.checked = !launchEl.checked;
    setBehaviourStatus(`Error: ${String(err)}`, "err");
  }
});
document.getElementById("btn-setup-open")?.addEventListener("click", () => void openSetup());

function openFolder(target: "app" | "providers" | "vocabularies" | "replacements") {
  invoke("open_folder", { target }).catch(console.error);
}

document.getElementById("btn-open-app-folder")?.addEventListener("click", () => openFolder("app"));
document.getElementById("btn-open-providers-folder")?.addEventListener("click", () => openFolder("providers"));
document.getElementById("btn-provider-folder")?.addEventListener("click", () => openFolder("providers"));
document.getElementById("btn-compare-providers")?.addEventListener("click", () => {
  invoke("open_provider_comparison").catch(console.error);
});
document.getElementById("btn-open-vocab-folder")?.addEventListener("click", () => openFolder("vocabularies"));

document.getElementById("btn-open-repl-folder")?.addEventListener("click", () => openFolder("replacements"));
document.getElementById("btn-repl-folder")?.addEventListener("click", () => openFolder("replacements"));

document.getElementById("btn-reload-providers")?.addEventListener("click", async () => {
  try {
    await invoke("reload_providers");
    await loadProviders();
    setInlineStatus(topbarStatusEl, `${providers.length} providers loaded`, "ok");
    window.setTimeout(() => setInlineStatus(topbarStatusEl, ""), 3000);
  } catch (err) {
    setInlineStatus(topbarStatusEl, String(err), "err");
  }
});

const unsavedRowEl = document.getElementById("unsaved-row") as HTMLElement;
const btnClose = document.getElementById("btn-close") as HTMLButtonElement;

function askAboutUnsaved(names: string[]) {
  const answered = unsavedRowEl.contains(document.activeElement);
  unsavedRowEl.hidden = names.length === 0;
  btnClose.hidden = names.length > 0;
  document.getElementById("unsaved-text")!.textContent = `Not saved: ${names.join(", ")}`;
  // Close and the question replace each other.
  if (names.length) unsavedRowEl.focus();
  else if (answered) btnClose.focus();
}

/** Providers and files with edits that were not saved. */
function unsavedNames(): string[] {
  const names = Array.from(providerDrafts.keys(), (id) => providers.find((p) => p.id === id)?.display_name ?? id);
  if (vocabDirty) names.push(selectedVocabName);
  if (unsavedFile()) names.push(unsavedFile());
  return names;
}

function closeWindow() {
  askAboutUnsaved([]);
  getCurrentWindow().hide().catch(console.error);
}

btnClose.addEventListener("click", () => {
  const names = unsavedNames();
  if (names.length) askAboutUnsaved(names);
  else closeWindow();
});

document.getElementById("btn-close-discard")?.addEventListener("click", () => {
  providerDrafts.clear();
  void renderProviderDetail();
  if (vocabDirty) {
    vocabDirty = false;
    void loadVocabFiles();
  }
  void discardEdits();
  closeWindow();
});

document.getElementById("btn-close-save")?.addEventListener("click", async () => {
  try {
    for (const id of Array.from(providerDrafts.keys())) {
      await saveProviderDraft(id);
    }
    await loadProviders();
    if (vocabDirty && !(await saveCurrentVocabFile())) return selectTab("vocabulary");
    if (!(await saveOpenFile())) return selectTab("replacements");
    closeWindow();
  } catch (err) {
    selectTab("providers");
    setProviderStatus(selectedProviderId, `Error: ${String(err)}`, "err");
    console.error("Failed to save settings:", err);
  }
});

listen("config://changed", async () => {
  // A profile was switched: provider, language and files may all differ. Unsaved edits stay,
  // except for the language, which belongs to the profile.
  for (const [id, draft] of providerDrafts) {
    for (const key of ["language", "languages", "language_code"]) delete draft[key];
    if (!Object.keys(draft).length) providerDrafts.delete(id);
  }
  const before = activeProviderId;
  await loadInitialConfig();
  if (activeProviderId !== before) selectedProviderId = activeProviderId;
  await Promise.all([loadProviders(), loadVocabFiles(), loadReplacements(), loadProfiles()]);
});

listen<number>("providers://reloaded", () => {
  void loadProviders();
});

async function initSettings() {
  getVersion()
    .then((version) => (document.getElementById("app-version")!.textContent = `- v${version}`))
    .catch(console.error);
  await loadInitialConfig();
  await Promise.all([loadProviders(), loadVocabFiles(), loadHistory()]);
  initReplacements();
  initProfiles();
  initStatistics();
  initTermMenu(historyListEl, historyStatusEl);
  initSetup();
  if (appConfig && !appConfig.setup_done) void openSetup();
}

void initSettings();
