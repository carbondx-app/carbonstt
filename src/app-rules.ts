/** Behaviour tab: windows where text is typed instead of pasted, or the other way round. */
import { invoke } from "@tauri-apps/api/core";
import { replaceKeepingFocus } from "./focus";

export interface AppRule {
  /** Program file name. Empty matches every program. */
  app: string;
  /** Part of the window title. Empty matches every title. */
  title: string;
  type_text: boolean;
}

const listEl = document.getElementById("app-rule-list")!;
const pickerEl = document.getElementById("rule-picker")!;
const addBtn = document.getElementById("btn-rule-add")!;
let rules: AppRule[] = [];
let onSave: (rules: AppRule[]) => void = () => {};

/** Kept at once, so that an edit made before this one is saved builds on it. */
function save(next: AppRule[]) {
  rules = next;
  onSave(next);
}

function field(value: string, placeholder: string, onChange: (value: string) => void, label = placeholder) {
  const input = document.createElement("input");
  input.type = "text";
  input.value = value;
  input.placeholder = placeholder;
  input.setAttribute("aria-label", label);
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

const removeLabel = ({ app, title }: AppRule) => `Remove ${[app, title].filter(Boolean).join(", ") || "rule"}`;

export function renderAppRules(next: AppRule[]) {
  rules = next;
  // Saving one field must not replace the next one, which the user has already moved to.
  if (next.length && listEl.children.length === next.length) {
    next.forEach((rule, index) => {
      const row = listEl.children[index];
      row.querySelector("select")!.value = rule.type_text ? "type" : "paste";
      row.querySelectorAll("input").forEach((input, i) => {
        if (input !== document.activeElement) input.value = i ? rule.title : rule.app;
      });
      row.querySelector("button")!.setAttribute("aria-label", removeLabel(rule));
    });
    return;
  }
  const update = (index: number, change: Partial<AppRule>) =>
    save(rules.map((r, i) => (i === index ? { ...r, ...change } : r)));
  replaceKeepingFocus(
    listEl,
    ...rules.map((rule, index) => {
      const row = document.createElement("div");
      row.className = "row-item";
      const mode = document.createElement("select");
      mode.append(new Option("Type", "type"), new Option("Paste", "paste"));
      mode.value = rule.type_text ? "type" : "paste";
      mode.setAttribute("aria-label", "How to insert");
      mode.addEventListener("change", () => update(index, { type_text: mode.value === "type" }));
      const remove = button("Remove", () => save(rules.filter((_, i) => i !== index)));
      remove.setAttribute("aria-label", removeLabel(rule));
      row.append(
        mode,
        field(rule.app, "Any program, or e.g. chrome.exe", (app) => update(index, { app }), "Program"),
        field(rule.title, "Any title, or a part of it", (title) => update(index, { title }), "Window title"),
        remove,
      );
      return row;
    }),
  );
}

async function openPicker() {
  const windows = await invoke<Array<{ app: string; title: string }>>("list_open_windows").catch(() => []);
  const close = () => {
    pickerEl.hidden = true;
    addBtn.focus();
  };
  const add = (rule: AppRule) => {
    close();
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
    button("Cancel", close),
  );
  pickerEl.append(manual);
  pickerEl.hidden = false;
}

export function initAppRules(saveRules: (rules: AppRule[]) => void) {
  onSave = saveRules;
  // Other systems do not tell which window has focus.
  if (!/Windows/.test(navigator.userAgent)) document.getElementById("app-rules")!.hidden = true;
  addBtn.addEventListener("click", () => void openPicker());
}
