/** The list of files in Vocabulary and Templates: a checkbox to use a file, its name to open it. */

export interface FileInfo {
  name: string;
  term_count: number;
  active: boolean;
}

interface Handlers {
  selected: string;
  /** For example ["term", "terms"]. */
  unit: [string, string];
  onSelect: (name: string) => void;
  onToggle: (name: string, active: boolean) => void;
}

export function renderFileList(list: HTMLElement, files: FileInfo[], { selected, unit, onSelect, onToggle }: Handlers) {
  // The rows are replaced, so keyboard focus is put back afterwards.
  const focused = list.contains(document.activeElement) ? (document.activeElement as HTMLElement) : null;
  const rows = files.map((file) => {
    const row = document.createElement("div");
    row.className = `vocab-item${file.name === selected ? " selected" : ""}`;

    const box = document.createElement("input");
    box.type = "checkbox";
    box.checked = file.active;
    box.dataset.file = file.name;
    box.dataset.tooltip = `Use ${file.name} when dictating`;
    box.setAttribute("aria-label", `Use ${file.name}`);
    box.addEventListener("click", (e) => e.stopPropagation());
    box.addEventListener("change", () => onToggle(file.name, box.checked));

    const open = document.createElement("button");
    open.type = "button";
    open.className = "vocab-item-info";
    open.dataset.file = file.name;
    if (file.name === selected) open.setAttribute("aria-current", "true");
    const name = document.createElement("span");
    name.className = "vocab-item-name";
    name.textContent = file.name;
    const count = document.createElement("span");
    count.className = "vocab-item-count";
    count.textContent = `${file.term_count} ${unit[file.term_count === 1 ? 0 : 1]}`;
    open.append(name, count);

    row.append(box, open);
    // Also reached by the button, whose click bubbles up.
    row.addEventListener("click", () => onSelect(file.name));
    return row;
  });
  list.replaceChildren(...rows);
  if (focused) {
    const same = Array.from(list.querySelectorAll<HTMLElement>("[data-file]")).find(
      (el) => el.dataset.file === focused.dataset.file && el.tagName === focused.tagName,
    );
    same?.focus();
  }
}
