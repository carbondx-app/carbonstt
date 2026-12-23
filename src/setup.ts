/** First-launch setup: languages, provider with key, microphone, first dictation. */
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { fetchOverview, languageName, LEVEL_NAMES, parseLanguage, rankProviders, suggestedFor, type Overview } from "./profiles";
import { enableAgain, replaceKeepingFocus } from "./focus";
import { chosenDevice, fillDevices, saveDevice } from "./devices";
import { prettyShortcut } from "./shortcut";

const byId = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const root = byId("setup");
const body = byId("setup-body");
const statusEl = byId("setup-status");
const nextBtn = byId<HTMLButtonElement>("btn-setup-next");
const backBtn = byId<HTMLButtonElement>("btn-setup-back");

const TITLES = ["Which languages do you dictate in?", "Choose a provider", "Check the microphone", "Try it"];
let step = 0;
let overview: Overview;
let languages: string[] = [];
let provider = "";
let apiKey = "";
let secretField: string | undefined;
/** Provider and key of the last successful test. */
let tested = "";
let level: HTMLElement | null = null;
/** Where keyboard focus was before setup opened. */
let opener: Element | null = null;
/** Not completed or skipped before. */
let firstRun = false;

function setStatus(message: string, type: "ok" | "err" | "" = "") {
  statusEl.textContent = message;
  statusEl.className = `inline-status ${type}`;
}

function paragraph(text: string) {
  const p = document.createElement("p");
  p.textContent = text;
  return p;
}

function button(label: string, onClick: () => void, className = "btn btn-secondary") {
  const el = document.createElement("button");
  el.type = "button";
  el.className = className;
  el.textContent = label;
  el.addEventListener("click", onClick);
  return el;
}

function renderLanguages() {
  const chips = document.createElement("div");
  chips.className = "chip-row";
  const offered = [...new Set([...languages, "en", "es", "de", "fr", "it", "pt", "pl", "lt", "lv", "et", "ru"])];
  for (const code of offered) {
    const position = languages.indexOf(code);
    const label = position === 0 ? `1. ${languageName(code)}` : languageName(code);
    const chip = button(
      label,
      () => {
        languages = position >= 0 ? languages.filter((c) => c !== code) : [...languages, code];
        render();
      },
      `chip${position >= 0 ? " on" : ""}`,
    );
    chip.setAttribute("aria-pressed", String(position >= 0));
    chip.dataset.key = code;
    chips.append(chip);
  }
  const other = document.createElement("input");
  other.type = "text";
  other.dataset.key = "other";
  other.placeholder = "Another language: name or code, then Enter";
  other.setAttribute("aria-label", "Another language");
  other.style.marginTop = "12px";
  other.addEventListener("keydown", (e) => {
    if (e.key !== "Enter") return;
    const code = parseLanguage(other.value, overview.known);
    if (!code) return setStatus("Enter a language name or a code such as pl", "err");
    if (!languages.includes(code)) languages.push(code);
    render();
  });
  replaceKeepingFocus(body, paragraph("The one you choose first has priority. You can change this later."), chips, other);
}

interface Field {
  key: string;
  type: string;
  options?: Array<string | { label: string; value: string }>;
}

/** The server in use, if the provider has several: an account often works on one only. */
function serverName(fields: Field[] | undefined, values: Record<string, unknown>): string | undefined {
  const field = fields?.find((f) => f.type === "select" && (f.key === "endpoint" || f.key === "region"));
  for (const option of field?.options ?? []) {
    if (typeof option !== "string" && option.value === values[field!.key]) return option.label;
  }
}

const testId = () => `${provider} ${apiKey.trim()}`;

async function testKey() {
  if (!secretField || !apiKey.trim()) throw "Enter the API key first";
  const id = testId();
  setStatus("Connecting...");
  await invoke("test_provider_connection", { id: provider, draftValues: { [secretField]: apiKey.trim() } });
  tested = id;
}

async function renderProviders() {
  const ranked = rankProviders(overview.providers, languages[0]);
  if (!ranked.some((p) => p.id === provider)) provider = ranked[0]?.id ?? "";
  const { values } = await invoke<{ values: Record<string, unknown> }>("get_provider_settings", { id: provider });
  const fields = (await invoke<Array<{ id: string; fields: Field[] }>>("list_providers")).find(
    (p) => p.id === provider,
  )?.fields;
  secretField = fields?.find((f) => f.type === "secret")?.key;
  apiKey = String((secretField && values[secretField]) || "");

  const list = document.createElement("div");
  ranked.forEach((p, index) => {
    const choice = button(
      "",
      () => {
        provider = p.id;
        setStatus("");
        renderProviders().catch((err) => setStatus(String(err), "err"));
      },
      `row-item setup-choice${p.id === provider ? " on" : ""}`,
    );
    choice.setAttribute("aria-pressed", String(p.id === provider));
    choice.dataset.key = p.id;
    const text = document.createElement("div");
    text.className = "grow";
    const sub = document.createElement("div");
    sub.className = "sub";
    const support = LEVEL_NAMES[p.levels[languages[0]] ?? "unconfirmed"];
    sub.textContent = [`${languageName(languages[0])}: ${support}`, suggestedFor(p, languages[0]) && p.highlight, p.free_trial].filter(Boolean).join(". ");
    text.append(p.name, sub);
    choice.append(text);
    if (index === 0) {
      const pill = document.createElement("span");
      pill.className = "status-pill live";
      pill.textContent = "Best match";
      choice.append(pill);
    }
    list.append(choice);
  });

  const key = document.createElement("input");
  key.type = "password";
  key.autocomplete = "off";
  key.placeholder = "Paste the API key here";
  key.setAttribute("aria-label", "API key");
  key.value = apiKey;
  key.addEventListener("input", () => (apiKey = key.value));
  const row = document.createElement("div");
  row.className = "mic-row";
  const test = button("Test API", async () => {
    const id = testId();
    test.disabled = true;
    try {
      await testKey();
      if (id === testId()) setStatus("Connection OK", "ok");
    } catch (err) {
      if (id === testId()) setStatus(String(err), "err");
    } finally {
      enableAgain(test);
    }
  });
  test.style.flexShrink = "0";
  row.append(key, test);
  row.style.margin = "10px 0";
  const chosen = overview.providers.find((p) => p.id === provider);
  const notes = ["Audio goes straight to this provider, with your own key. Test with invented text, never confidential data."];
  if (chosen?.note) notes.push(chosen.note);
  const server = serverName(fields, values);
  if (server) notes.push(`Server: ${server}. You can change it later in Providers.`);
  // The key stays in view: a long list would push it out.
  list.style.maxHeight = "230px";
  list.style.overflowY = "auto";
  replaceKeepingFocus(body, list, row, paragraph(notes.join(" ")));
  if (chosen?.has_signup_page) {
    const open = () => invoke("open_provider_page", { id: chosen.id }).catch((err) => setStatus(String(err), "err"));
    const signUp = document.createElement("p");
    signUp.append("No key yet? ", button(`Sign up at ${chosen.name} ↗`, () => void open(), "link-button"));
    body.append(signUp);
  }
  list.querySelector(".on")?.scrollIntoView({ block: "nearest" });
}

function renderMicrophone() {
  const meter = document.createElement("div");
  meter.className = "mic-meter";
  level = document.createElement("div");
  level.className = "mic-meter-fill";
  meter.append(level);
  const play = button("Play Sample", () => void sample?.play());
  play.disabled = true;
  let sample: HTMLAudioElement | null = null;
  const record = button(
    "Record 5 s Sample",
    async () => {
      record.disabled = play.disabled = true;
      setStatus("Recording 5 seconds... speak now");
      try {
        const { name, hostapi } = chosenDevice(device);
        const { peak, wav } = await invoke<{ peak: number; wav: string }>("test_microphone", {
          deviceName: name,
          hostapi,
        });
        sample = new Audio(`data:audio/wav;base64,${wav}`);
        play.disabled = false;
        if (peak < 2) setStatus("No sound. Check the mute switch, or choose another microphone", "err");
        else setStatus("The microphone works", "ok");
      } catch (err) {
        setStatus(String(err), "err");
      } finally {
        enableAgain(record);
      }
    },
    "btn btn-primary",
  );
  const row = document.createElement("div");
  row.className = "mic-row";
  row.style.marginBottom = "12px";
  row.append(record, play);
  const device = document.createElement("select");
  device.setAttribute("aria-label", "Microphone");
  device.style.marginBottom = "12px";
  device.addEventListener("change", () => {
    saveDevice(device)
      .then(() => setStatus("Microphone saved", "ok"))
      .catch((err) => setStatus(String(err), "err"));
  });
  fillDevices(device)
    .then((found) => found || setStatus("No microphones found", "err"))
    .catch((err) => setStatus(String(err), "err"));
  body.replaceChildren(
    paragraph("Speak as you would when dictating. The sample is not sent anywhere."),
    device,
    row,
    meter,
  );
}

async function renderTry() {
  const { hotkeys, active_replacements: templates } = await invoke<{
    hotkeys: { toggle: string; discard: string };
    active_replacements: string[];
  }>("get_config");
  const toggle = prettyShortcut(hotkeys.toggle) || "the ● button in the overlay";
  const area = document.createElement("textarea");
  area.placeholder = `Click here, press ${toggle}, speak, then press ${toggle} again.`;
  area.setAttribute("aria-label", "Try dictating here");
  area.style.minHeight = "120px";
  const discard = prettyShortcut(hotkeys.discard);
  const [file, phrase] =
    languages[0] === "lt"
      ? ["templates_lt.txt", "šablonas naujas laiškas"]
      : ["templates_en.txt", "template new email"];
  body.replaceChildren(
    paragraph(`${toggle} starts and inserts. ${discard ? `${discard} discards; the text stays in History.` : ""}`),
    area,
    paragraph(
      templates.includes(file)
        ? `Then say only "${phrase}" to insert an example template.`
        : "Word lists, templates and the look of the overlay are in Settings.",
    ),
  );
  area.focus();
}

function render() {
  level = null;
  setStatus("");
  byId("setup-title").textContent = TITLES[step];
  byId("setup-step").textContent = `Step ${step + 1} of ${TITLES.length}`;
  backBtn.style.visibility = step === 0 ? "hidden" : "visible";
  nextBtn.textContent = step === TITLES.length - 1 ? "Finish" : "Next";
  if (step === 0) renderLanguages();
  else if (step === 1) renderProviders().catch((err) => setStatus(String(err), "err"));
  else if (step === 2) renderMicrophone();
  else renderTry().catch((err) => setStatus(String(err), "err"));
}

async function useProvider() {
  if (!secretField || !apiKey.trim()) throw "Enter the API key first, or skip setup for now";
  if (tested !== testId()) await testKey();
  await invoke("save_provider_settings", { id: provider, values: { [secretField]: apiKey.trim() } });
  await invoke("choose_provider", { provider, languages });
}

/** The button that was pressed may be gone, and the new title tells what comes next. */
function goTo(newStep: number) {
  step = newStep;
  render();
  byId("setup-title").focus();
}

/** The page behind setup is covered, so Tab must not reach it. */
function setPageInert(inert: boolean) {
  for (const el of document.querySelectorAll<HTMLElement>("body > header, body > nav, body > main, body > footer")) {
    el.inert = inert;
  }
}

async function next() {
  nextBtn.disabled = true;
  try {
    if (step === 0) {
      if (!languages.length) throw "Choose at least one language";
      await invoke("set_languages", { languages });
      overview = await fetchOverview();
    } else if (step === 1) {
      await useProvider();
    } else if (step === TITLES.length - 1) {
      return await close();
    }
    goTo(step + 1);
  } catch (err) {
    setStatus(String(err), "err");
    // Disabling it took the focus away.
    nextBtn.disabled = false;
    if (!root.contains(document.activeElement)) nextBtn.focus();
  } finally {
    nextBtn.disabled = false;
  }
}

async function close() {
  root.hidden = true;
  setPageInert(false);
  const back = opener instanceof HTMLElement && opener !== document.body ? opener : null;
  (back ?? document.querySelector<HTMLElement>(".nav-tab.active"))?.focus();
  await invoke("update_behaviour", { patch: { setup_done: true } }).catch(console.error);
}

export async function openSetup() {
  opener = document.activeElement;
  overview = await fetchOverview();
  const saved = await invoke<{ setup_done: boolean }>("get_config");
  firstRun = !saved.setup_done;
  languages = [...overview.languages];
  const system = parseLanguage(navigator.language.split("-")[0], overview.known);
  if (firstRun && system && overview.known.includes(system)) languages = [...new Set([system, ...languages])];
  provider = tested = "";
  step = 0;
  root.hidden = false;
  setPageInert(true);
  render();
  const problem = firstRun && (await invoke<string | null>("get_config_problem"));
  if (problem) setStatus(problem, "err");
  nextBtn.focus();
}

export function initSetup() {
  nextBtn.addEventListener("click", () => void next());
  backBtn.addEventListener("click", () => goTo(step - 1));
  byId("btn-setup-skip").addEventListener("click", () => void close());
  listen<number>("audio://level", (e) => {
    if (level) level.style.width = `${e.payload}%`;
  });
}
