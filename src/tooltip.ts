/** Tooltips for elements with `data-tooltip`, replacing the high-contrast native ones. */

const SHOW_DELAY_MS = 450;
const GAP = 6;

const tip = document.createElement("div");
tip.className = "tooltip";
tip.setAttribute("role", "tooltip");
document.body.appendChild(tip);

let owner: HTMLElement | null = null;
let timer: number | undefined;

function hide() {
  window.clearTimeout(timer);
  tip.classList.remove("visible");
}

function show(target: HTMLElement) {
  if (!target.isConnected || !target.dataset.tooltip) return;
  tip.textContent = target.dataset.tooltip;
  const anchor = target.getBoundingClientRect();
  const { width, height } = tip.getBoundingClientRect();
  // Stay inside the window: the overlay is barely taller than its buttons.
  const left = anchor.left + (anchor.width - width) / 2;
  const above = anchor.top - height - GAP;
  tip.style.left = `${Math.max(GAP, Math.min(left, window.innerWidth - width - GAP))}px`;
  tip.style.top = `${above >= GAP ? above : anchor.bottom + GAP}px`;
  tip.classList.add("visible");
}

document.addEventListener("mouseover", (event) => {
  const target = (event.target as Element).closest<HTMLElement>("[data-tooltip]");
  if (target === owner) return;
  owner = target;
  hide();
  if (target) timer = window.setTimeout(() => show(target), SHOW_DELAY_MS);
});
document.documentElement.addEventListener("mouseleave", () => {
  owner = null;
  hide();
});
document.addEventListener("pointerdown", hide, true);
document.addEventListener("scroll", hide, true);
window.addEventListener("blur", hide);
