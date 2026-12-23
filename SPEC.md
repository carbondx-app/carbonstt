# carbonstt — Engineering Specification

## 1. Overview
`carbonstt` is an open-source, portable, cross-platform desktop dictation utility (Windows 11 primary; macOS & Linux supported) built with **Tauri v2** (Rust backend + Vanilla TypeScript/CSS UI).

Design goals:
- **Branding**: Mixed brushed white (`carbon`) and warm copper-orange (`stt`) on deep carbon surfaces (`#0E1013`, `#15181D`, `#252A33`, `#F0A468`) matching `carbondx`.
- **Portable-first layout**: All runtime files (`providers/*.toml`, `vocabularies/*.txt`, `replacements/*.txt`, `config.json`, `history.json`, daily logs) live **in the same folder as the executable** whenever that folder is writable (or at the repo root during `cargo tauri dev`). Only falls back to `%APPDATA%/carbonstt` (or `~/.config/carbonstt`) if the binary directory is read-only (e.g., `Program Files` or `/Applications`).
- **Speed & responsiveness**: Native Rust audio capture/resampling (`cpal` + `rubato`), async WebSockets (`tokio-tungstenite`), sub-5ms local processing, tiny idle memory footprint.
- **Declarative provider plugins**: Every STT backend is defined by a `.toml` manifest in `providers/*.toml`. Adding or editing a provider requires zero Rust recompilation.
- **Standalone vocabularies**: Plain-text `.txt` word lists stored in `vocabularies/*.txt` (one term per line, `#` comments allowed), toggleable in the Vocabulary tab and auto-injected into supporting providers up to each provider's `vocabulary.max_terms` limit.
- **Credential storage**: Defaults to OS keychain (`keyring` crate) under service `"carbonstt"`, username `"<provider_id>.<field_key>"`, with an optional `"portable_secrets"` toggle in Behaviour to store API keys in a local `secrets.json` next to the executable for USB/multi-PC portability.

## 2. Core Modules (`src-tauri/src/`)
- `platform.rs`: Windows `WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW` so clicking/dragging the overlay never steals keyboard focus from the active app. Also active-monitor rect calculation and virtual-screen bounds validation.
- `config.rs`: Portable-first `app_data_dir()` resolver (checks exe dir -> repo root in dev -> OS config dir fallback), `AppConfig` (`config.json`), `HistoryEntry` (last 50 entries in `history.json`), `keyring` + optional portable `secrets.json` read/write helpers. A damaged `config.json` is renamed, not overwritten; a damaged `secrets.json` is an error. On Unix these files are readable by the user only.
- `vocab.rs`: Discover `.txt` and `.md` files in `<data_dir>/vocabularies/`, parse/deduplicate/comment-strip terms, save/import/export files, merge active lists for a session. Importing never replaces a file.
- `provider/mod.rs`: `ProviderManifest` TOML schema, loader reading `<data_dir>/providers/*.toml`, template renderer (`{{key}}`, `{{languages_json_array}}`, `{{vocabulary_json_array}}`, `{{vocabulary_csv}}`, `{{uuid}}`, `{{request_id}}`, `{{endpoint_host}}`).
- `provider/generic_ws.rs`: Unified async WebSocket client supporting:
  - Audio transport: `binary` (raw PCM16LE) and `json_base64` (formatted via `audio_frame_template`).
  - Optional HTTP `preflight_url` validation before opening WS.
  - Optional `on_open` / `on_open_if_vocab` JSON config frame + `needs_ready` handshake wait (5s timeout).
  - Optional periodic `keepalive_frame` timer.
  - Incoming parser modes:
    - `json_events`: match `event_type_path` with optional `condition_path == condition_equals` and `partial_mode` (`replace` vs `append_delta`).
    - `soniox_tokens`: parse `tokens[]` (`is_final: true` vs `false`) into stable finals + live partial.
    - `gemini_bidi`: parse `setupComplete`, `serverContent.interimInputTranscription.text`, `serverContent.inputTranscription.text`.
  - Clean ASCII punctuation normalization (curly quotes, em/en dashes, ellipsis, NBSP -> standard ASCII).
- `audio.rs`: `cpal` input enumeration (WASAPI ranked first on Windows), device resolution by `name + hostapi`, 5 s test recording with a live peak level, returned as WAV for playback, native-rate capture resampled via `rubato` into target `sample_rate` mono `i16` little-endian `chunk_ms` frames.
- `session.rs`: `DictationEngine` state machine (`Idle`, `Connecting`, `WaitingReady`, `Recording`, `Finishing`):
  - Stages `finals: Vec<String>` + `partial: String` (emits `dictation://text` and `dictation://status` to overlay).
  - `commit(wait_for_final)`: closes mic, drains audio queue (up to 1s), waits 350ms tail settle, sends `flush` frame, waits up to 5s for `FlushComplete` (if `confirms_flush`) or `FinalTranscript`, clears staged text, saves to history, injects text.
  - Held text: a session that ends by itself (provider error, no new text for `idle_stop_secs`, `max_minutes` reached) or whose insertion fails keeps its text in the overlay. Only the user inserts it, and a new dictation never includes it.
  - `discard()` and `stop()` save the staged text to History first.
  - `stop()`: stops mic, sends `terminate` frame, closes WS immediately (prevents idle per-minute billing).
- `replace.rs`: templates, commands and corrections from `replacements/*.txt`. A `start words: a, b` line sets the words before template names for that file; otherwise `template_words` applies. Rules apply to the whole staged text at each update, so the overlay shows what will be inserted; the text as heard is kept underneath. A template on its own, unchanged for 1.2 s, (or said last, with `template_commit_after_text`) raises `TemplateReady` and is committed if that session is still running.
- `profiles.rs`: language support levels from the manifests' `[languages]` table, and profiles. The active profile is captured from the settings when switching away from it.
- `stats.rs`: counts per month and provider in `stats.json`.
- `tray.rs`: state dot on the tray icon.
- Connection check: a WebSocket ping every 5 s while recording. An answer missing for 3 s warns, for 15 s ends the session with its text held. Providers that never answered a ping are not judged.
- `sound.rs`: short generated tones through the default output.
- `history.rs`: past dictations in one of four modes (`keep`, `clear_on_exit`, `session`, `off`), each entry labelled inserted, discarded or not inserted. Session and off never write to disk.
- `inject.rs`: Waits for hotkey modifiers to release (then `paste_delay_ms`), then either saves clipboard -> copies text -> sends `Ctrl+V` (`Cmd+V` on macOS) -> waits `restore_delay_ms` -> restores previous clipboard unless something newer was copied (`arboard` + `enigo`), OR types Unicode characters directly (`enigo`).
- `hotkeys.rs`: Global shortcuts via `tauri-plugin-global-shortcut` (default: `F9` toggle, `F10` commit, `F8` discard, `Ctrl+Alt+V` settings, `Ctrl+Alt+H` history, `Ctrl+Shift+Q` quit, `Ctrl+F9` insert last dictation again; hold to talk and next profile are unset) plus non-blocking worker queue. Commit and discard are registered only while the overlay has something to act on, and released a second later.

## 3. UI Windows (`src/`)
- `overlay.html` + `overlay.ts`: Frameless translucent card, draggable anywhere except buttons/resize corner, copper border, live text preview (white finals + copper interim partial), status pill with profile (if there are several) and provider, Cancel (`✕`) and Record (`●`) / Commit (`✓`) buttons. Colours and text size are CSS variables set by `overlay-look.ts`; `overlay.css` from the data folder is applied last. `overlay-design.ts` shows the same markup and styles (`overlay-card.css`) as a live preview.
- `settings.html` + `settings.ts`: Carbon & Copper window with these tabs, plus the first-launch setup (`setup.ts`):
  1. **Providers** (provider card sidebar + dynamic form generated from `[[fields]]` + Test Connection + Reload Providers + Open Providers Folder)
  2. **Vocabulary** (`.txt` file checklist, inline editor, Import/Export, Open Folder, active provider term cap indicator)
  3. **Templates** (`replacements.ts`: file checklist, editor with line errors, "Try it")
  4. **Profiles** (`profiles.ts`: profiles, languages, support per provider)
  5. **Microphone** (device dropdown, Refresh, 5 s sample with level bar and playback)
  6. **Hotkeys** (interactive key-combo capture, duplicate validation)
  7. **Behaviour** (clipboard/typing options, exceptions per window in `app-rules.ts`, portable secrets toggle, overlay geometry/auto-hide, logging, Open App Folder; its Overlay Design page has a preview, themes, opacity, colours and `overlay.css`)
  8. **History** (searchable last 50 dictations, preview, copy, clear, right-click a word or Add Word: `term-menu.ts`)
  9. **Statistics** (`statistics.ts`)

## 4. Checks
`npm run build` (types and pages) and `cargo test --lib` in `src-tauri/`. Both run for every pull request.
