/** Overlay Design: themes and a live preview made of the overlay's own markup and styles. */
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { applyLook, setLevel, sourceName, type Look } from "./overlay-look";
import cardCss from "./overlay-card.css?inline";
import overlayPage from "./overlay.html?raw";
import themeCss from "./theme.css?inline";

export interface LookConfig {
  overlay_opacity: number;
  overlay_font_size: number;
  overlay_accent: string;
  overlay_text_color: string;
  overlay_background: string;
  overlay_compact: boolean;
  overlay_level: boolean;
  overlay_timer: boolean;
  profiles: { name: string }[];
  active_profile: string;
}

type Colours = Pick<LookConfig, "overlay_text_color" | "overlay_accent" | "overlay_background">;

const colours = (text: string, accent: string, background: string): Colours => ({
  overlay_text_color: text,
  overlay_accent: accent,
  overlay_background: background,
});

const THEMES: Array<[string, Colours]> = [
  ["Carbon", colours("#F3F4F6", "#F0A468", "#0E1013")],
  ["Light", colours("#1B1F24", "#B4501A", "#FFFFFF")],
  ["Midnight", colours("#E6EDF7", "#7CB7FF", "#0F1A2E")],
  ["High contrast", colours("#FFFFFF", "#FFD60A", "#000000")],
];

const host = document.getElementById("overlay-preview")!;
const themesEl = document.getElementById("overlay-themes")!;
const shadow = host.attachShadow({ mode: "open" });
const card = new DOMParser().parseFromString(overlayPage, "text/html").getElementById("overlay-card")!;
const part = (id: string) => shadow.getElementById(id)!;
const userStyle = document.createElement("style");

let config: LookConfig | null = null;
let provider = "";

function draw(next: LookConfig) {
  const look: Look = {
    opacity: next.overlay_opacity,
    font_size: next.overlay_font_size,
    accent: next.overlay_accent,
    text_color: next.overlay_text_color,
    background: next.overlay_background,
    compact: next.overlay_compact,
  };
  applyLook(host, card, look);
  // The heights of the real window.
  host.style.height = next.overlay_compact ? "48px" : "112px";
  const source = sourceName(next.profiles.length > 1 ? next.active_profile : "", provider);
  const time = next.overlay_timer ? "0:09" : "";
  part("status-pill").classList.toggle("brief", next.overlay_compact);
  part("status-label").textContent = next.overlay_compact
    ? time
    : `recording${time && ` ${time}`}${source && ` - ${source}`}`;
  part("level-meter").style.display = next.overlay_level ? "inline-flex" : "none";
  for (const button of themesEl.querySelectorAll("button")) {
    const theme = THEMES.find(([name]) => name === button.textContent)![1];
    const used = Object.entries(theme).every(
      ([key, value]) => String(next[key as keyof Colours]).toUpperCase() === value,
    );
    button.classList.toggle("on", used);
    button.setAttribute("aria-pressed", String(used));
  }
}

/** Show the saved look. */
export function renderPreview(next: LookConfig, providerName: string) {
  config = next;
  provider = providerName;
  draw(next);
}

/** Show a value that is still being changed. */
export function previewLook(change: Partial<LookConfig>) {
  if (config) draw({ ...config, ...change });
}

async function loadUserCss() {
  userStyle.textContent = await invoke<string>("get_overlay_css").catch(() => "");
}

export function initOverlayDesign(onTheme: (theme: Colours) => void) {
  const base = document.createElement("style");
  // The real card moves its window when dragged; this one must not.
  const still = ".overlay-card, .overlay-card * { -webkit-app-region: no-drag !important; }";
  base.textContent = [themeCss, cardCss, still].join("\n");
  card.inert = true;
  shadow.append(base, card, userStyle);
  part("transcript").innerHTML =
    'The quick brown fox jumps over the lazy dog, <span class="transcript-partial">and then it runs</span>';
  part("status-pill").classList.add("recording");
  part("btn-record").style.display = "none";
  part("btn-commit").style.display = "inline-flex";
  setLevel(part("level-meter"), 60);

  themesEl.replaceChildren(
    ...THEMES.map(([name, theme]) => {
      const button = document.createElement("button");
      button.type = "button";
      button.className = "chip theme-chip";
      button.textContent = name;
      button.style.setProperty("--swatch", theme.overlay_background);
      button.style.setProperty("--swatch-accent", theme.overlay_accent);
      button.addEventListener("click", () => onTheme(theme));
      return button;
    }),
  );

  for (const el of document.querySelectorAll<HTMLInputElement>("#tab-overlay-design [data-setting]")) {
    el.addEventListener("input", () => {
      if (el.type === "checkbox") previewLook({ [el.dataset.setting!]: el.checked });
      else if (el.type !== "number") previewLook({ [el.dataset.setting!]: el.value });
      else if (el.checkValidity() && el.value) previewLook({ [el.dataset.setting!]: el.valueAsNumber });
    });
  }
  void listen("overlay://css", () => void loadUserCss());
  void loadUserCss();
}
