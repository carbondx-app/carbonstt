/** Profiles tab: profiles, the user's languages and what each provider supports. */
import { invoke } from "@tauri-apps/api/core";
import { replaceKeepingFocus } from "./focus";

export type Level = "strong" | "supported" | "limited" | "unconfirmed" | "unsupported";

export const LEVEL_NAMES: Record<Level, string> = {
  strong: "Strong",
  supported: "Supported",
  limited: "Limited",
  unconfirmed: "Unconfirmed",
  unsupported: "Not supported",
};
const LEVEL_ORDER: Level[] = ["strong", "supported", "unconfirmed", "limited", "unsupported"];

export interface ProviderLanguages {
  id: string;
  name: string;
  active: boolean;
  levels: Record<string, Level>;
  several: boolean;
  note?: string | null;
  source?: string | null;
  checked?: string | null;
  free_trial?: string | null;
  has_signup_page: boolean;
  suggest_order?: number | null;
  highlight?: string | null;
  suggest_for?: string[] | null;
}

interface Profile {
  name: string;
  provider: string;
  language: unknown;
  vocabularies: string[];
  replacements: string[];
}

export interface Overview {
  languages: string[];
  known: string[];
  providers: ProviderLanguages[];
  profiles: Profile[];
  active_profile: string;
}

export const fetchOverview = () => invoke<Overview>("get_profiles_overview");

const names = new Intl.DisplayNames(["en"], { type: "language" });
export function languageName(code: string): string {
  try {
    return names.of(code) ?? code;
  } catch {
    return code;
  }
}

/** Whether the suggested order and highlight count for `language`. */
export const suggestedFor = (p: ProviderLanguages, language: string) => p.suggest_for?.includes(language) ?? true;

/** Best for `language` first: published support, then the suggested order. */
export function rankProviders(providers: ProviderLanguages[], language: string): ProviderLanguages[] {
  const score = (p: ProviderLanguages) => LEVEL_ORDER.indexOf(p.levels[language] ?? "unconfirmed");
  const order = (p: ProviderLanguages) => (suggestedFor(p, language) ? p.suggest_order : null) ?? 1000;
  return [...providers].sort((a, b) => score(a) - score(b) || order(a) - order(b) || a.name.localeCompare(b.name));
}

/** A name such as "Lithuanian (lt)" or a code; `null` if it is neither. */
export function parseLanguage(text: string, known: string[]): string | null {
  const wanted = text.trim().toLowerCase();
  const inBrackets = /\(([a-z]{2,3})\)$/.exec(wanted)?.[1];
  if (inBrackets) return inBrackets;
  const named = known.find((code) => languageName(code).toLowerCase() === wanted);
  return named ?? (/^[a-z]{2,3}$/.test(wanted) ? wanted : null);
}

const byId = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const statusEl = byId("profile-status");
const nameEl = byId<HTMLInputElement>("profile-name");
const providerEl = byId<HTMLSelectElement>("profile-provider");
const addEl = byId<HTMLInputElement>("language-add");

let overview: Overview | null = null;
let chosen: string[] = [];

function setStatus(message: string, type: "ok" | "err" | "" = "") {
  statusEl.textContent = message;
  statusEl.className = `inline-status ${type}`;
}

function button(label: string, onClick: () => void, className = "btn btn-secondary"): HTMLButtonElement {
  const el = document.createElement("button");
  el.type = "button";
  el.className = className;
  el.textContent = label;
  el.addEventListener("click", onClick);
  return el;
}

function rowItem(title: string, ...subs: string[]): HTMLElement {
  const row = document.createElement("div");
  row.className = "row-item";
  const text = document.createElement("div");
  text.className = "grow";
  text.append(title);
  for (const sub of subs) {
    const small = document.createElement("div");
    small.className = "sub";
    small.textContent = sub;
    text.append(small);
  }
  row.append(text);
  return row;
}

async function run(command: string, args: Record<string, unknown>, done: string) {
  try {
    await invoke(command, args);
    await loadProfiles();
    setStatus(done, "ok");
    return true;
  } catch (err) {
    setStatus(String(err), "err");
    return false;
  }
}

function renderProfiles(data: Overview) {
  const providerName = (id: string) => data.providers.find((p) => p.id === id)?.name ?? id;
  const rows = data.profiles.map((profile) => {
    const language = Array.isArray(profile.language) ? profile.language.join(", ") : profile.language;
    const row = rowItem(
      profile.name,
      `${providerName(profile.provider)}  -  ${language || "auto"}`,
      `Vocabulary: ${profile.vocabularies.join(", ") || "none"}`,
      `Templates: ${profile.replacements.join(", ") || "none"}`,
    );
    if (profile.name === data.active_profile) {
      row.classList.add("active");
      const pill = document.createElement("span");
      pill.className = "status-pill live";
      pill.textContent = "Active";
      row.append(pill);
    } else {
      const { name } = profile;
      const use = button("Use", () => void run("switch_profile", { name }, `Using ${name}`));
      use.setAttribute("aria-label", `Use ${name}`);
      use.dataset.key = `use:${name}`;
      row.append(use);
    }
    const remove = button("Delete", () => {
      if (remove.classList.contains("btn-danger-confirm")) {
        void run("delete_profile", { name: profile.name }, `Deleted ${profile.name}`);
        return;
      }
      remove.textContent = "Confirm";
      remove.setAttribute("aria-label", `Confirm: delete ${profile.name}`);
      remove.classList.add("btn-danger-confirm");
      window.setTimeout(() => {
        remove.textContent = "Delete";
        remove.setAttribute("aria-label", `Delete ${profile.name}`);
        remove.classList.remove("btn-danger-confirm");
      }, 3000);
    });
    remove.setAttribute("aria-label", `Delete ${profile.name}`);
    remove.dataset.key = `delete:${profile.name}`;
    row.append(remove);
    return row;
  });
  if (!rows.length) rows.push(rowItem("No profiles yet", "Your current settings become the profile \"Default\" when you add one."));
  replaceKeepingFocus(byId("profile-list"), ...rows);
}

function renderNewProfile(data: Overview) {
  chosen = chosen.filter((code) => data.languages.includes(code));
  if (!chosen.length) chosen = data.languages.slice(0, 1);
  replaceKeepingFocus(
    byId("profile-languages"),
    ...data.languages.map((code) => {
      const on = chosen.includes(code);
      const chip = button(
        languageName(code),
        () => {
          // Kept in the order of "Your Languages", so the first has priority.
          const next = on ? chosen.filter((c) => c !== code) : [...chosen, code];
          chosen = data.languages.filter((c) => next.includes(c));
          renderNewProfile(data);
        },
        `chip${on ? " on" : ""}`,
      );
      chip.setAttribute("aria-pressed", String(on));
      chip.dataset.key = code;
      return chip;
    }),
  );
  const previous = providerEl.value;
  const ranked = rankProviders(data.providers, chosen[0]);
  providerEl.replaceChildren(
    ...ranked.map((p) => new Option(`${p.name} (${LEVEL_NAMES[p.levels[chosen[0]]] ?? "Unconfirmed"})`, p.id)),
  );
  if (previous && ranked.some((p) => p.id === previous)) providerEl.value = previous;
  renderHint(data);
}

function renderHint(data: Overview) {
  const provider = data.providers.find((p) => p.id === providerEl.value);
  if (!provider) return;
  const missing = chosen.filter((code) => provider.levels[code] === "unsupported").map(languageName);
  const hints = [];
  if (missing.length) hints.push(`${provider.name} does not list ${missing.join(", ")}.`);
  if (chosen.length > 1 && !provider.several) hints.push(`${provider.name} takes one language: ${languageName(chosen[0])}.`);
  byId("profile-hint").textContent = hints.join(" ");
}

function renderLanguages(data: Overview) {
  const save = (languages: string[], done: string) => void run("set_languages", { languages }, done);
  replaceKeepingFocus(
    byId("language-list"),
    ...data.languages.map((code, index) => {
      const row = rowItem(`${languageName(code)} (${code})`, index === 0 ? "Priority" : "");
      row.style.maxWidth = "360px";
      const up = button("Up", () => {
        const next = [...data.languages];
        next.splice(index - 1, 0, ...next.splice(index, 1));
        save(next, "Order saved");
      });
      up.disabled = index === 0;
      up.setAttribute("aria-label", `Move up ${languageName(code)}`);
      up.dataset.key = `up:${code}`;
      const remove = button("Remove", () => save(data.languages.filter((c) => c !== code), `Removed ${languageName(code)}`));
      remove.disabled = data.languages.length === 1;
      remove.setAttribute("aria-label", `Remove ${languageName(code)}`);
      remove.dataset.key = `remove:${code}`;
      row.append(up, remove);
      return row;
    }),
  );
  byId("language-options").replaceChildren(
    ...data.known
      .filter((code) => !data.languages.includes(code))
      .map((code) => new Option("", `${languageName(code)} (${code})`)),
  );
}

function renderSupport(data: Overview) {
  const table = byId("support-table");
  const head = document.createElement("tr");
  for (const title of ["Provider", ...data.languages.map(languageName)]) {
    const th = document.createElement("th");
    th.textContent = title;
    head.append(th);
  }
  const rows = rankProviders(data.providers, data.languages[0]).map((provider) => {
    const tr = document.createElement("tr");
    const name = document.createElement("td");
    name.textContent = provider.name;
    name.dataset.tooltip = [provider.note, provider.checked && `Checked ${provider.checked}`, provider.source]
      .filter(Boolean)
      .join(" - ");
    tr.append(name);
    for (const language of data.languages) {
      const level = provider.levels[language] ?? "unconfirmed";
      const td = document.createElement("td");
      const text = document.createElement("span");
      text.className = `level-${level}`;
      text.textContent = LEVEL_NAMES[level];
      td.append(text);
      tr.append(td);
    }
    return tr;
  });
  table.replaceChildren(head, ...rows);
}

export async function loadProfiles() {
  try {
    overview = await fetchOverview();
    renderProfiles(overview);
    renderLanguages(overview);
    renderNewProfile(overview);
    renderSupport(overview);
  } catch (err) {
    setStatus(String(err), "err");
  }
}

async function addLanguage() {
  if (!overview || !addEl.value.trim()) return;
  const code = parseLanguage(addEl.value, overview.known);
  if (!code) {
    setStatus("Choose a language from the list or enter its code, such as pl", "err");
    return;
  }
  if (await run("set_languages", { languages: [...overview.languages, code] }, `Added ${languageName(code)}`)) {
    addEl.value = "";
  }
}

export function initProfiles() {
  providerEl.addEventListener("change", () => overview && renderHint(overview));
  byId("btn-profile-create").addEventListener("click", async () => {
    const name = nameEl.value.trim();
    const args = { name, provider: providerEl.value, languages: chosen };
    if (await run("create_profile", args, `Using ${name}`)) nameEl.value = "";
  });
  byId("btn-language-add").addEventListener("click", () => void addLanguage());
  addEl.addEventListener("keydown", (e) => {
    if (e.key === "Enter") void addLanguage();
  });
}
