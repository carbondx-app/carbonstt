# Changelog

The version number is set in `src-tauri/Cargo.toml` and shown at the top of Settings.

## Unreleased

### Added
- History: **Add Word** does the same as right-clicking a word, also with the keyboard.

### Fixed
- Settings and setup keep the keyboard focus after a choice, a save or a new setup step. Tab no longer reaches the page
  behind setup.
- Screen readers name the action of each hotkey and the row of each button, and read out status messages.
- Windows High Contrast shows which tab, provider, file and language is chosen.
- Exceptions for some windows: text typed right after leaving a field was lost.
- The privacy note of Compare Providers Live is shown as text, not only on hover.

## 0.4.0 - 2026-12-23

First public release.

### Added
- Overlay Design: live preview and four themes, one of them light.
- Switch profile and provider from the top of Settings.
- The recording time in the overlay can be turned off in Behaviour.

### Changed
- `F8` and `F10` are free for other applications unless you are dictating or text is waiting.
- The overlay shows the profile and the provider, or only the provider if there are fewer than two profiles.
- Compact overlay: only a pulsing red dot while recording. Problems still show their text.
- Compact overlay: the line is always filled with the latest words.
- New general examples in English and Lithuanian: three templates and a short word list each.
- Medical modes and prompts of providers are off unless you turn them on.
- New installations: overlay hidden when idle, no microphone activity or timer, and the system language suggested in
  setup.
- Behaviour settings are grouped into cards.
- **Reset Overlay Position** replaces Save Overlay Position; the position is saved automatically.
- Templates: On/Off label for the open file; the test result shows only with a test sentence.
- Buttons are as high as the dropdowns and fields next to them.
- No more `setup.exe`: its updates replaced edited word lists and templates. Use the portable zip or the `.msi`.

### Fixed
- A damaged `config.json` is kept under another name, and a damaged `secrets.json` is never overwritten.
- Unsaved provider settings were lost when a profile or language changed.
- Importing a vocabulary replaced a file with the same name.
- Templates page was cut off in a small window; file lists work with the keyboard.
- No spell check underlining in Settings and setup.
- Settings and overlay windows load only their own content. On macOS and Linux, other users cannot read your files.
- The overlay returns to view after a monitor or resolution change.

## 0.3.2 - 2026-12-23

### Added
- Each template file can have its own words to say before a template name, for example "template" in English and
  "šablonas" in Lithuanian. Files without them use the general words, as before.
- **Open in Editor** opens a vocabulary or template file in your default text editor. Changes show when you return.
  `.md` files work too.
- Profiles list their vocabularies and templates. The active profile is shown at the top, next to the provider.
- Templates: optionally insert automatically also when a template ends a longer dictation.
- First setup: **Test API**, a sign-up link, the server in use, and a choice of microphone.

### Changed
- First setup suggests AssemblyAI, Omi and reson8 after Soniox for English. Other languages still go by support first.
- Setup saves the key and switches provider only after the connection test succeeds.
- Opacity, text size, colours and `overlay.css` moved to **Overlay Design**, opened at the end of Behaviour.
- Start, Tray and Sounds comes first in Behaviour. Page headings no longer overlap the settings when scrolling.
- One **Close** button instead of Save and Cancel, which did not match settings that save at once. It asks if a
  provider or file has unsaved edits. Reload Providers moved to the Providers tab.
- Neutral grey drop-down lists with a softer highlight, and lighter help text that is easier to read.
- Removed your own 👍/👎 ratings of language support.
- The provider list shows only which provider is active. The language support comparison is folded in Profiles.
- History: "Always write this instead of" appears only after you change the spelling.

### Fixed
- Unsaved vocabulary edits were lost when another file was opened. They are now saved, as in Templates.

## 0.3.1 - 2026-12-22

### Added
- The tray icon shows a red dot while recording, grey while connecting or finishing, and yellow for a problem. It can be
  turned off in Behaviour.
- **Copy Last Dictation** in the tray and overlay menu.
- "No connection" warning when the provider stops answering, usually within 8 seconds. After about 15 seconds without an
  answer the dictation stops and keeps its text. Before, a lost network could go unnoticed for much longer.
- A warning after inserting if the connection failed at the end, because the last words may be missing.

## 0.3.0 - 2026-12-22

### Added
- **Templates:** say "template" (or "šablonas") and a name to insert a whole text. Said on its own, it
  is inserted at once; this can be turned off. English and Lithuanian examples are included.
- **Commands and corrections:** `spoken phrase => replacement`, for example "new paragraph" or "millimetres" to "mm".
  They only change the text. The example command files are off until you select them in Settings > Templates.
- **Profiles** remember provider, language, vocabularies and templates. Switch in Settings, from the tray or overlay menu,
  or with a hotkey.
- **Your languages** with a priority order, and how well each provider supports them. You can add your own rating.
- **Type instead of paste in chosen windows**, by program or window title, for example Remote Desktop (Windows).
- Hold to talk, for a key or a foot pedal mapped to a key.
- Right-click a word in History to add it to a vocabulary, or to always correct it.
- Overlay text size, colours and a compact one-line layout. `overlay.css` allows any other change.
- Optional sounds, and start at sign-in.
- First-launch setup: languages, provider with key, microphone, first dictation.
- Statistics: dictations, words and estimated time saved. Only counts are saved, never text.

### Changed
- Line breaks are shown in the overlay.

## 0.2.0 - 2026-12-22

### Added
- Deepgram and Speechmatics as providers, and reson8's Rumble 2 model with 56 languages.
- Text that could not be inserted stays in the overlay until you insert or dismiss it.
- `Ctrl+F9` inserts the last dictation again. History entries can be inserted too (Windows).
- History modes: keep, clear on exit, in memory only, off.
- Automatic stop after a time without new text, and at a maximum length.
- Adjustable delays for pasting and for restoring the clipboard.
- "No sound" warning, recording timer and small microphone activity bars in the overlay. The bars can be turned off.
- A 5-second microphone sample that you can play back.
- A notification at start when the overlay is hidden (Windows).
- Link to a live comparison of providers.
- Version number in Settings.

### Changed
- **Soniox uses the Global / US server by default**, because Soniox must approve access to its EU server. If you use
  the EU server without having chosen it yourself, select it under Regional Endpoint and save.
- Shorter provider list and descriptions. The Providers tab opens on the active provider.
- **Set as Active** also saves your changes to that provider.
- Overlay settings come first in Behaviour.
- Overlay buttons become partly transparent together with the overlay.
- A copied History entry blinks once.
- OpenAI uses `gpt-live-transcribe`. Models that providers have withdrawn are no longer offered.
- `pack-portable.ps1` updates `dist-portable/carbonstt` in place and keeps settings, history, keys and word lists.

## 0.1.0 - 2026-12-21

First version: overlay, seven providers, vocabularies, hotkeys and history.
