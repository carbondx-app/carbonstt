const SUPER_NAME = /Mac/.test(navigator.userAgent)
  ? "Cmd"
  : /Windows/.test(navigator.userAgent)
    ? "Win"
    : "Super";

const KEY_NAMES: Record<string, string> = {
  Slash: "/",
  Backslash: "\\",
  Period: ".",
  Comma: ",",
  Semicolon: ";",
  Quote: "'",
  Backquote: "`",
  Minus: "-",
  Equal: "=",
  BracketLeft: "[",
  BracketRight: "]",
};

/** Stored shortcut (`Ctrl+Shift+Slash`) as shown to the user (`Ctrl+Shift+/`). Empty stays empty. */
export function prettyShortcut(shortcut: string): string {
  return shortcut
    .split("+")
    .map((key) =>
      key === "Super" ? SUPER_NAME : (KEY_NAMES[key] ?? key.replace(/^(Key|Digit)(?=\w$)/, "")),
    )
    .join("+");
}
