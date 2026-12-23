/** Colours, size and labels of the overlay, shared with the preview in Overlay Design. */

export interface Look {
  /** Percent. */
  opacity: number;
  font_size: number;
  /** Colours are "#RRGGBB". */
  accent: string;
  text_color: string;
  background: string;
  compact: boolean;
}

/** "#F0A468" as "240, 164, 104". */
function rgb(hex: string): string {
  const value = parseInt(hex.slice(1), 16);
  return `${value >> 16}, ${(value >> 8) & 255}, ${value & 255}`;
}

function isLight(hex: string): boolean {
  const [r, g, b] = rgb(hex).split(", ").map(Number);
  return r * 0.299 + g * 0.587 + b * 0.114 > 140;
}

/** The theme's own values suit a dark background; these replace them on a light one. */
const ON_LIGHT: Record<string, string> = {
  "--status-warn": "#92400E",
  "--status-error": "#B91C1C",
  "--status-recording": "#DC2626",
  "--text-muted": "#5B6370",
  "--carbon-border": "#BFC5CE",
};

/** `root` holds the colour variables, `card` is the overlay card in it. */
export function applyLook(root: HTMLElement, card: HTMLElement, look: Look) {
  const { style } = root;
  style.setProperty("--transcript-size", `${look.font_size}px`);
  style.setProperty("--copper", look.accent);
  style.setProperty("--copper-border", `rgba(${rgb(look.accent)}, 0.65)`);
  style.setProperty("--text-on-copper", isLight(look.accent) ? "#0E1013" : "#FFFFFF");
  style.setProperty("--text-primary", look.text_color);
  style.setProperty("--outline", look.background);
  const light = isLight(look.background);
  for (const [name, value] of Object.entries(ON_LIGHT)) {
    if (light) style.setProperty(name, value);
    else style.removeProperty(name);
  }
  card.classList.toggle("compact", look.compact);
  applyOpacity(root, look);
}

export function applyOpacity({ style }: HTMLElement, look: Look) {
  const alpha = Math.max(10, Math.min(100, Math.round(look.opacity))) / 100;
  style.setProperty("--overlay-bg", `rgba(${rgb(look.background)}, ${alpha})`);
  // Buttons fade too, but less, and only their background: the symbols must stay readable.
  // The dark tick on copper needs more of its background than the light symbols do.
  const control = isLight(look.background) ? "228, 231, 236" : "37, 42, 51";
  style.setProperty("--control-bg", `rgba(${control}, ${Math.max(0.5, alpha)})`);
  style.setProperty("--commit-bg", `rgba(${rgb(look.accent)}, ${Math.max(0.8, alpha)})`);
}

/** Different heights, so that the bars read as sound and not as a block. */
const BAR_SHAPE = [0.6, 1, 0.8, 0.5];

export function setLevel(meter: HTMLElement, level: number) {
  // Speech peaks are low on a linear scale; the square root makes them visible.
  const height = Math.sqrt(level / 100);
  Array.from(meter.children as HTMLCollectionOf<HTMLElement>).forEach((bar, i) => {
    bar.style.transform = `scaleY(${Math.max(0.2, height * BAR_SHAPE[i]).toFixed(2)})`;
  });
}

/** "Work emails - Soniox", or the provider alone if there is no profile to name. */
export const sourceName = (profile?: string, provider?: string) => [profile, provider].filter(Boolean).join(" - ");
