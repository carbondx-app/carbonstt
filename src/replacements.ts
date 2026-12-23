/** Templates tab: files with templates, commands and corrections. */
import { invoke } from "@tauri-apps/api/core";
import { renderFileList, type FileInfo } from "./file-list";

interface Check {
  errors: Array<{ line: number; message: string }>;
  warnings: string[];
  result: string;
}

const kind = "replacements";
const byId = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const listEl = byId("repl-file-list");
const editorEl = byId<HTMLTextAreaElement>("repl-editor");
const statusEl = byId("repl-status");
const activeEl = byId("repl-active");
const resultEl = byId("repl-result");
const problemsEl = byId("repl-problems");
const sampleEl = byId<HTMLInputElement>("repl-sample");
const saveBtn = byId<HTMLButtonElement>("btn-repl-save");
const deleteBtn = byId<HTMLButtonElement>("btn-repl-delete");
const openBtn = byId<HTMLButtonElement>("btn-repl-open");
const wordsEl = byId<HTMLInputElement>("template-words");
const newForm = byId("repl-new-form");
const newName = byId<HTMLInputElement>("repl-new-name");

let files: FileInfo[] = [];
let selected = "";
let dirty = false;
let checkSeq = 0;
let checkTimer: number | undefined;

function setStatus(message: string, type: "ok" | "err" | "" = "") {
  statusEl.textContent = message;
  statusEl.className = `inline-status ${type}`;
}

/** The line that sets this file's start words; it stands above the first template. */
const START_WORDS = /^\s*start words\s*:(?!.*=>)(.*)$/i;

function startWordsAt(lines: string[]): number {
  const firstTemplate = lines.findIndex((l) => l.trim().startsWith("["));
  const index = lines.findIndex((l) => START_WORDS.test(l));
  return firstTemplate >= 0 && index > firstTemplate ? -1 : index;
}

function showStartWords() {
  const lines = editorEl.value.split("\n");
  byId("template-words-row").hidden = !lines.some((l) => l.trim().startsWith("["));
  if (document.activeElement === wordsEl) return;
  wordsEl.value = START_WORDS.exec(lines[startWordsAt(lines)] ?? "")?.[1].trim() ?? "";
}

function writeStartWords() {
  const lines = editorEl.value.split("\n");
  const words = wordsEl.value.trim();
  const index = startWordsAt(lines);
  if (index >= 0) lines.splice(index, 1, ...(words ? [`start words: ${words}`] : []));
  else if (words) {
    const afterComments = lines.findIndex((l) => !l.trim().startsWith("#"));
    lines.splice(afterComments < 0 ? lines.length : afterComments, 0, `start words: ${words}`);
  }
  editorEl.value = lines.join("\n");
  edited();
}

function edited() {
  if (!dirty) {
    dirty = true;
    render();
  }
  checkSoon();
}

async function check() {
  const seq = ++checkSeq;
  try {
    const { errors, warnings, result } = await invoke<Check>("check_replacements", {
      content: editorEl.value,
      sample: sampleEl.value,
    });
    if (seq !== checkSeq) return;
    problemsEl.textContent = [...errors.map((e) => `Line ${e.line}: ${e.message}`), ...warnings].join("\n");
    resultEl.textContent = result;
    resultEl.hidden = !sampleEl.value.trim();
  } catch (err) {
    setStatus(String(err), "err");
  }
}

function checkSoon() {
  window.clearTimeout(checkTimer);
  checkTimer = window.setTimeout(() => void check(), 250);
}

function render() {
  byId("repl-title").textContent = selected ? `${selected}${dirty ? " *" : ""}` : "Select a file";
  const active = files.some((f) => f.name === selected && f.active);
  activeEl.hidden = !selected;
  activeEl.textContent = active ? "On" : "Off";
  activeEl.classList.toggle("live", active);
  editorEl.disabled = saveBtn.disabled = deleteBtn.disabled = openBtn.disabled = !selected;
  showStartWords();
  renderFileList(listEl, files, {
    selected,
    unit: ["entry", "entries"],
    onSelect: (name) => void select(name),
    onToggle: (name, active) => void setActive(name, active),
  });
}

async function setActive(name: string, active: boolean) {
  try {
    const { active_replacements: current } = await invoke<{ active_replacements: string[] }>("get_config");
    const next = current.filter((n) => n !== name);
    if (active) next.push(name);
    await invoke("update_behaviour", { patch: { active_replacements: next } });
    files = files.map((f) => (f.name === name ? { ...f, active } : f));
    setStatus("");
    render();
    void check();
  } catch (err) {
    setStatus(String(err), "err");
    await loadReplacements();
  }
}

async function select(name: string) {
  if (dirty && name !== selected && !(await save())) return;
  try {
    const content = (await invoke<string>("read_vocab_file", { kind, name })).replace(/\r\n/g, "\n");
    // Setting the same text again would move the cursor.
    if (name !== selected || content !== editorEl.value) editorEl.value = content;
    selected = name;
    dirty = false;
    resetDelete();
    render();
    void check();
  } catch (err) {
    setStatus(String(err), "err");
  }
}

async function save(): Promise<boolean> {
  if (!selected) return false;
  try {
    const count = await invoke<number>("save_vocab_file", { kind, name: selected, content: editorEl.value });
    dirty = false;
    files = files.map((f) => (f.name === selected ? { ...f, term_count: count } : f));
    render();
    setStatus("Saved", "ok");
    void check();
    return true;
  } catch (err) {
    setStatus(String(err), "err");
    return false;
  }
}

export async function loadReplacements() {
  try {
    const config = await invoke<{ template_words: string }>("get_config");
    wordsEl.placeholder = config.template_words;
    files = await invoke<FileInfo[]>("list_vocab_files", { kind });
    if (!files.some((f) => f.name === selected)) {
      selected = "";
      dirty = false;
      editorEl.value = "";
    }
    render();
    if (!selected && files.length) await select((files.find((f) => f.active) ?? files[0]).name);
    else if (selected && !dirty) await select(selected);
  } catch (err) {
    setStatus(String(err), "err");
  }
}

/** Name of the open file if it has unsaved edits. */
export const unsavedFile = () => (dirty ? selected : "");

/** `false` if saving failed. */
export async function saveOpenFile(): Promise<boolean> {
  return !dirty || save();
}

export async function discardEdits() {
  if (!dirty) return;
  dirty = false;
  await loadReplacements();
}

function resetDelete() {
  deleteBtn.textContent = "Delete";
  deleteBtn.classList.remove("btn-danger-confirm");
}

function cancelNew() {
  newForm.classList.remove("open");
  byId("btn-repl-new").focus();
}

async function create() {
  if (!newName.value.trim()) return;
  try {
    const file = await invoke<FileInfo>("create_vocab_file", { kind, name: newName.value });
    newForm.classList.remove("open");
    await loadReplacements();
    await select(file.name);
    editorEl.focus();
  } catch (err) {
    setStatus(String(err), "err");
  }
}

export function initReplacements() {
  editorEl.addEventListener("input", () => {
    edited();
    showStartWords();
  });
  editorEl.addEventListener("keydown", (e) => {
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "s") {
      e.preventDefault();
      void save();
    }
  });
  sampleEl.addEventListener("input", checkSoon);
  wordsEl.addEventListener("input", writeStartWords);
  openBtn.addEventListener("click", async () => {
    // The other editor must start from what is shown here.
    if (dirty && !(await save())) return;
    invoke("open_vocab_file", { kind, name: selected }).catch((err) => setStatus(String(err), "err"));
  });
  saveBtn.addEventListener("click", () => void save());
  deleteBtn.addEventListener("click", async () => {
    if (!deleteBtn.classList.contains("btn-danger-confirm")) {
      deleteBtn.textContent = "Confirm Delete";
      deleteBtn.classList.add("btn-danger-confirm");
      window.setTimeout(resetDelete, 3000);
      return;
    }
    resetDelete();
    try {
      await invoke("delete_vocab_file", { kind, name: selected });
      setStatus(`Deleted ${selected}`, "ok");
      selected = "";
      dirty = false;
      await loadReplacements();
    } catch (err) {
      setStatus(String(err), "err");
    }
  });
  byId("btn-repl-new").addEventListener("click", () => {
    newForm.classList.toggle("open");
    newName.value = "";
    newName.focus();
  });
  byId("btn-repl-create").addEventListener("click", () => void create());
  byId("btn-repl-create-cancel").addEventListener("click", cancelNew);
  newName.addEventListener("keydown", (e) => {
    if (e.key === "Enter") void create();
    if (e.key === "Escape") cancelNew();
  });
}
