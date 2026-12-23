/** Behaviour tab: windows where text is typed instead of pasted, or the other way round. */
import { invoke } from "@tauri-apps/api/core";

export interface AppRule {
  /** Program file name. Empty matches every program. */
  app: string;
  /** Part of the window title. Empty matches every title. */
  title: string;
  type_text: boolean;
}

const listEl = document.getElementById("app-rule-list")!;
const pickerEl = document.getElementById("rule-picker")!;
let rules: AppRule[] = [];
let save: (rules: AppRule[]) => void = () => {};

function field(value: string, placeholder: string, onChange: (value: string) => void) {
  const input = document.createElement("input");
  input.type = "text";
  input.value = value;
  input.placeholder = placeholder;
  input.setAttribute("aria-label", placeholder);
  input.addEventListener("change", () => onChange(input.value.trim()));
  return input;
}

function button(label: string, onClick: () => void) {
  const el = document.createElement("button");
  el.type = "button";
  el.className = "btn btn-secondary";
  el.textContent = label;
  el.addEventListener("click", onClick);
  return el;
}

export function renderAppRules(next: AppRule[]) {
  rules = next;
  const update = (index: number, change: Partial<AppRule>) =>
    save(rules.map((r, i) => (i === index ? { ...r, ...change } : r)));
  listEl.replaceChildren(
    ...rules.map((rule, index) => {
      const row = document.createElement("div");
      row.className = "row-item";
      const mode = document.createElement("select");
      mode.append(new Option("Type", "type"), new Option("Paste", "paste"));
      mode.value = rule.type_text ? "type" : "paste";
      mode.setAttribute("aria-label", "How to insert");
      mode.addEventListener("change", () => update(index, { type_text: mode.value === "type" }));
      row.append(
        mode,
        field(rule.app, "Any program, or e.g. chrome.exe", (app) => update(index, { app })),
        field(rule.title, "Any title, or a part of it", (title) => update(index, { title })),
        button("Remove", () => save(rules.filter((_, i) => i !== index))),
      );
      return row;
    }),
  );
}

async function openPicker() {
  const windows = await invoke<Array<{ app: string; title: string }>>("list_open_windows").catch(() => []);
  const add = (rule: AppRule) => {
    pickerEl.hidden = true;
    save([...rules, rule]);
  };
  const programs = new Map<string, string[]>();
  for (const { app, title } of windows) programs.set(app, [...(programs.get(app) ?? []), title]);
  pickerEl.replaceChildren(
    ...Array.from(programs, ([app, titles]) => {
      const row = document.createElement("button");
      row.type = "button";
      row.className = "row-item";
      const text = document.createElement("div");
      text.className = "grow";
      const sub = document.createElement("div");
      sub.className = "sub";
      sub.textContent = titles.join(" | ");
      text.append(app, sub);
      row.append(text);
      row.addEventListener("click", () => add({ app, title: "", type_text: true }));
      return row;
    }),
  );
  const manual = document.createElement("div");
  manual.className = "row-item";
  const title = field("", "Or: any window whose title contains...", () => {});
  manual.append(
    title,
    button("Add", () => title.value.trim() && add({ app: "", title: title.value.trim(), type_text: true })),
    button("Cancel", () => (pickerEl.hidden = true)),
  );
  pickerEl.append(manual);
  pickerEl.hidden = false;
}

export function initAppRules(onSave: (rules: AppRule[]) => void) {
  save = onSave;
  // Other systems do not tell which window has focus.
  if (!/Windows/.test(navigator.userAgent)) document.getElementById("app-rules")!.hidden = true;
  document.getElementById("btn-rule-add")!.addEventListener("click", () => void openPicker());
}
