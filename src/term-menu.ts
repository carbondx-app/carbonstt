/** History: right-click a word, or use Add Word, to add it to a vocabulary or to always correct it. */
import { invoke } from "@tauri-apps/api/core";

const byId = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const menu = byId("term-menu");
const wordEl = byId<HTMLSelectElement>("term-word");
const textEl = byId<HTMLInputElement>("term-text");
const fileEl = byId<HTMLSelectElement>("term-file");
const correctEl = byId<HTMLInputElement>("term-correct");
const statusEl = byId("term-status");
let heard = "";
let edited = false;
let at = { x: 0, y: 0 };
/** The button that opened the menu, if it was not opened with the mouse. */
let opener: HTMLElement | null = null;

/** The selected text, or else the word at this point. */
function wordAt(event: MouseEvent): string {
  const selection = window.getSelection();
  const selected = selection?.toString().trim() ?? "";
  if (selected && selection?.containsNode(event.target as Node, true)) return selected.replace(/\s+/g, " ");
  const range = document.caretRangeFromPoint?.(event.clientX, event.clientY);
  if (!range || range.startContainer.nodeType !== Node.TEXT_NODE) return "";
  const text = range.startContainer.textContent ?? "";
  const part = /[\p{L}\p{M}\p{N}_-]/u;
  let start = range.startOffset;
  let end = start;
  while (start > 0 && part.test(text[start - 1])) start--;
  while (end < text.length && part.test(text[end])) end++;
  return text.slice(start, end).replace(/^[-_]+|[-_]+$/g, "");
}

function updateCorrection() {
  const differs = textEl.value.trim() !== heard && textEl.value.trim() !== "";
  byId("term-correct-row").hidden = !differs;
  if (!edited) correctEl.checked = differs;
  if (!differs) correctEl.checked = false;
  byId("term-correct-label").textContent = `Always write this instead of "${heard}"`;
  place();
}

/** Keep the menu inside the window; its height changes with the checkbox. */
function place() {
  const { width, height } = menu.getBoundingClientRect();
  menu.style.left = `${Math.max(8, Math.min(at.x, window.innerWidth - width - 8))}px`;
  menu.style.top = `${Math.max(8, Math.min(at.y, window.innerHeight - height - 8))}px`;
}

function close() {
  // Dismissed by a click while Add was still working.
  if (menu.hidden) return;
  menu.hidden = true;
  opener?.focus();
}

function chooseWord(word: string) {
  heard = word;
  edited = false;
  textEl.value = word;
  updateCorrection();
}

/** The same menu without a mouse: the word is chosen from a list instead of pointed at. */
export async function openForText(text: string, button: HTMLElement) {
  const words = [...new Set(text.match(/[\p{L}\p{N}][\p{L}\p{M}\p{N}_-]*/gu) ?? [])].filter((w) => w.length <= 80);
  if (!words.length) return;
  const { left, bottom } = button.getBoundingClientRect();
  wordEl.replaceChildren(...words.map((w) => new Option(w, w)));
  await open(words[0], left, bottom + 4, button);
  wordEl.focus();
}

async function open(word: string, x: number, y: number, from: HTMLElement | null = null) {
  if (!word || word.length > 80) return;
  const files = await invoke<Array<{ name: string; active: boolean }>>("list_vocab_files").catch(() => []);
  opener = from;
  byId("term-word-row").hidden = !from;
  statusEl.textContent = "";
  files.sort((a, b) => Number(b.active) - Number(a.active));
  fileEl.replaceChildren(...files.map((f) => new Option(f.name, f.name)), new Option("Do not add, only correct", ""));
  at = { x, y };
  menu.hidden = false;
  chooseWord(word);
  textEl.focus();
  textEl.select();
}

export function initTermMenu(list: HTMLElement, historyStatus: HTMLElement) {
  list.addEventListener("contextmenu", (event) => {
    if (!(event.target as Element).closest(".history-entry-text")) return;
    event.preventDefault();
    void open(wordAt(event), event.clientX, event.clientY);
  });
  wordEl.addEventListener("change", () => chooseWord(wordEl.value));
  textEl.addEventListener("input", updateCorrection);
  correctEl.addEventListener("change", () => (edited = true));
  byId("btn-term-cancel").addEventListener("click", close);
  document.addEventListener("pointerdown", (event) => {
    // The click decides where focus goes; moving it could scroll the list under the pointer.
    if (!menu.contains(event.target as Node)) menu.hidden = true;
  });
  menu.addEventListener("keydown", (event) => {
    // In an open list, Escape closes only the list.
    if (event.key === "Escape" && !(event.target as Element).closest("option")) close();
    if (event.key === "Enter" && event.target === textEl) byId("btn-term-add").click();
  });
  byId("btn-term-add").addEventListener("click", async () => {
    const term = textEl.value.trim();
    const done: string[] = [];
    try {
      if (correctEl.checked) {
        await invoke("add_correction", { heard, correct: term });
        done.push(`"${heard}" becomes "${term}"`);
      }
      if (fileEl.value) {
        const added = await invoke<boolean>("add_vocab_term", { name: fileEl.value, term });
        done.push(added ? `"${term}" added to ${fileEl.value}` : `"${term}" is already in ${fileEl.value}`);
      }
      if (!done.length) throw "Choose a vocabulary or change the spelling";
      historyStatus.textContent = done.join("; ");
      historyStatus.className = "inline-status ok";
      close();
    } catch (err) {
      statusEl.textContent = [...done, String(err)].join("; ");
    }
  });
}
