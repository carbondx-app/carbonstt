/** Statistics tab. */
import { invoke } from "@tauri-apps/api/core";

interface Counts {
  dictations: number;
  words: number;
  seconds: number;
}
type Months = Record<string, Record<string, Counts>>;

const statusEl = document.getElementById("stats-status")!;
const wpmEl = document.getElementById("typing-wpm") as HTMLInputElement;
const clearBtn = document.getElementById("btn-stats-clear") as HTMLButtonElement;
let months: Months = {};

export function duration(seconds: number): string {
  const minutes = Math.round(seconds / 60);
  if (minutes < 1) return `${Math.round(seconds)} s`;
  return minutes < 60 ? `${minutes} min` : `${Math.floor(minutes / 60)} h ${minutes % 60} min`;
}

export function secondsSaved({ words, seconds }: Counts, wordsPerMinute: number): number {
  return Math.max(0, (words / wordsPerMinute) * 60 - seconds);
}

function cell(text: string, tag: "td" | "th" = "td", numeric = false) {
  const el = document.createElement(tag);
  el.textContent = text;
  if (numeric) el.className = "num";
  return el;
}

function render() {
  const speed = Number(wpmEl.value) || 40;
  const total: Counts = { dictations: 0, words: 0, seconds: 0 };
  const rows: HTMLElement[] = [];
  for (const month of Object.keys(months).sort().reverse()) {
    for (const [provider, counts] of Object.entries(months[month])) {
      total.dictations += counts.dictations;
      total.words += counts.words;
      total.seconds += counts.seconds;
      const row = document.createElement("tr");
      row.append(
        cell(month),
        cell(provider),
        cell(counts.dictations.toLocaleString("en"), "td", true),
        cell(counts.words.toLocaleString("en"), "td", true),
        cell(duration(counts.seconds), "td", true),
        cell(duration(secondsSaved(counts, speed)), "td", true),
      );
      rows.push(row);
    }
  }
  const tiles: Array<[string, string]> = [
    [total.dictations.toLocaleString("en"), "dictations"],
    [total.words.toLocaleString("en"), "words"],
    [duration(total.seconds), "dictated"],
    [duration(secondsSaved(total, speed)), "saved, estimated"],
  ];
  document.getElementById("stats-tiles")!.replaceChildren(
    ...tiles.map(([value, label]) => {
      const tile = document.createElement("div");
      tile.className = "stat-tile";
      const strong = document.createElement("strong");
      strong.textContent = value;
      const span = document.createElement("span");
      span.textContent = label;
      tile.append(strong, span);
      return tile;
    }),
  );
  const head = document.createElement("tr");
  head.append(cell("Month", "th"), cell("Provider", "th"));
  for (const title of ["Dictations", "Words", "Dictated", "Saved"]) head.append(cell(title, "th", true));
  document.getElementById("stats-table")!.replaceChildren(...(rows.length ? [head, ...rows] : []));
}

export async function loadStatistics() {
  try {
    months = await invoke<Months>("get_statistics");
    statusEl.textContent = "";
    render();
  } catch (err) {
    statusEl.textContent = String(err);
    statusEl.className = "inline-status err";
  }
}

export function initStatistics() {
  wpmEl.addEventListener("input", render);
  const reset = () => {
    clearBtn.textContent = "Clear Statistics";
    clearBtn.classList.remove("btn-danger-confirm");
  };
  clearBtn.addEventListener("click", async () => {
    if (!clearBtn.classList.contains("btn-danger-confirm")) {
      clearBtn.textContent = "Confirm Clear";
      clearBtn.classList.add("btn-danger-confirm");
      window.setTimeout(reset, 3000);
      return;
    }
    reset();
    await invoke("clear_statistics").catch((err) => (statusEl.textContent = String(err)));
    await loadStatistics();
  });
}
