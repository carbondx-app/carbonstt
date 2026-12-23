<p align="center">
  <img src="src-tauri/icons/icon.png" width="112" alt="carbonstt logo">
</p>

<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/wordmark-dark.svg">
    <img src="docs/images/wordmark-light.svg" width="260" alt="carbonstt">
  </picture>
</h1>

<p align="center">
  <b>Dictate into any desktop app, directly through the best speech-to-text providers.</b><br>
  Your own API key, no service in between. Portable and fast, built with Rust and Tauri v2.
</p>

<p align="center">
  <b>English</b> | <a href="#lietuviškai">Lietuviškai</a>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/license-MIT-F0A468" alt="MIT license">
  <img src="https://img.shields.io/badge/platform-Windows%20%7C%20macOS%20%7C%20Linux-252A33" alt="Windows, macOS, Linux">
</p>

<p align="center">
  <img src="docs/images/overlay.png" width="720" alt="carbonstt overlay showing live dictation: confirmed text in white, interim text in copper">
</p>

Press a hotkey, speak, and watch the text appear in a small floating overlay. Press it again, and carbonstt inserts the text into the application you were working in. The overlay never takes keyboard focus.

## Straight to the provider
Many dictation apps send your voice through their own servers and resell someone else's speech recognition. carbonstt connects your computer directly to the provider you choose:

- **No middleman**: audio goes only to that provider. carbonstt has no server and no account.
- **The provider's own price**: you pay for what you use, without a carbonstt subscription.
- **Current models**: pick the provider and model that work best for your language, and switch at any time.

## Features
- **Choice of provider**: nine realtime speech-to-text services, using your own API key.
- **Custom vocabulary**: plain-text word lists sent to providers that support them. Add names and terms that are often misheard.
- **Templates and voice commands**: say "template new email" to insert a whole text, or "new paragraph" for a line break. See [below](#templates-and-commands).
- **Profiles**: switch provider, language, vocabularies and templates together, for example between work emails in English and notes in Lithuanian.
- **Hard to lose text**: after a connection error, automatic stop or failed paste, the text stays in the overlay until you insert or dismiss it.
- **Live feedback**: warnings when no sound arrives or the connection is lost, and optionally microphone activity and a timer. The tray icon shows when you are recording.
- **Automatic stop**: a forgotten dictation ends by itself, so it does not keep costing money. It never inserts text on its own.
- **Your look**: light and dark themes, your own colours, opacity and a one-line layout with a live preview, or your own `overlay.css`.
- **Portable**: on Windows, unzip and run. Settings stay beside the executable.
- **Extensible**: each provider is a TOML file, so many services can be added without recompiling. See [`providers/_schema.md`](providers/_schema.md).
- **Medical options**: several providers have a medical model or mode, off by default. See [the list](#included-realtime-websocket-providers).
- **Any microphone** your operating system lists, with a 5-second test recording you can play back.

| Providers | Templates |
|---|---|
| ![Providers in Settings: API key, server, model and languages](docs/images/settings-providers.png) | ![Templates in Settings: a template file and a test sentence](docs/images/settings-templates.png) |
| **Profiles** | **History** |
| ![Profiles in Settings: three profiles with provider, language and files](docs/images/settings-profiles.png) | ![History in Settings: recent dictations with search](docs/images/settings-history.png) |
| **Overlay Design** | **First setup** |
| ![Overlay Design in Settings: live preview in the light theme](docs/images/settings-overlay.png) | ![First setup: choosing a provider](docs/images/setup.png) |

## Getting started
1. Download a build from [Releases](https://github.com/carbondx-app/carbonstt/releases). On Windows, unzip `carbonstt-windows-portable.zip` into a folder of your own, or use the `.msi`.
2. Start it. The builds are not signed, so Windows may warn you: choose *More info > Run anyway*. The first-launch setup asks for your languages, suggests providers, and tests your API key and microphone.
3. Click into the application you want to write in and press `F9`.

| Default hotkey | Action |
|---|---|
| `F9` | Start dictation; press again to commit |
| `F10` | Commit and insert text |
| `F8` | Discard (kept in History) or dismiss |
| `Ctrl+F9` | Insert the last dictation again |
| `Ctrl+Alt+V` | Settings |
| `Ctrl+Alt+H` | History |
| `Ctrl+Shift+Q` | Quit |
| not set | Hold to talk (also for a foot pedal mapped to a key) |
| not set | Next profile |

`F8` and `F10` are taken only while you dictate or text is waiting; otherwise other applications can use them. The overlay hides when you are not dictating, which can be changed in Settings > Behaviour.

Windows 11 is the primary platform. The macOS and Linux builds are made automatically and have **not yet been tried on real machines**. Reports are welcome.

## Templates and commands
Plain-text files in the `replacements` folder, edited in Settings > Templates:

```text
# Say "template new email" (or "šablonas ...") to insert this text.
[new email]
Hello,

Thank you for your email.

Kind regards,

[meeting notes]
Topics:

Decisions:
```

```text
# spoken phrase => replacement; \n is a line break
new paragraph => \n\n
millimetres => mm
```

- `start words: template, macro` above the first template sets what to say before the names in that file. Without it, "template", "šablonas" and "šabloną" all work.
- A template said on its own is inserted at once. In the middle of a dictation it only adds its text. Both can be changed in Settings > Templates: turn automatic insertion off, or also use it when a template ends a longer dictation.
- Commands and corrections never insert anything by themselves.
- Text before the first template is read as commands, so keep templates and commands in separate files.
- Three example templates are included in English and in Lithuanian. Replace them with your own.

Text is pasted by default. If an application does not accept that, such as Remote Desktop, add it under Settings > Behaviour > **Exceptions for some windows** (Windows). Typed line breaks press Enter, which can submit a form.

## Privacy
- Audio and active vocabulary terms are sent to the provider you select. Check its terms before dictating confidential data.
- API keys are stored in the operating system's keychain by default. **Portable secrets** stores them in a local `secrets.json` file instead.
- By default the last 50 dictations, including discarded ones, are saved unencrypted in `history.json` on your computer. In Behaviour you can have them deleted on exit, kept in memory only, or not kept at all. The History tab clears them at any time.
- Statistics are counts per month and provider in `stats.json`, never text. They stay on your computer and can be turned off.
- Always review the text before using it. Some providers offer medical models, but carbonstt is not a medical device.

## Portable Folder Layout
carbonstt keeps everything next to `carbonstt.exe`. If it is installed into a read-only folder such as `Program Files`, as with the `.msi`, it uses `%APPDATA%\carbonstt` instead:

```text
carbonstt/
├── carbonstt.exe
├── config.json              # created on first save
├── history.json             # last 50 dictations
├── stats.json               # counts for Statistics
├── overlay.css              # your overlay styles, if you create them
├── carbonstt.<date>.log     # logs of the last days, without dictated text
├── providers/               # drop or edit .toml files here!
│   ├── soniox.toml
│   ├── assemblyai.toml
│   ├── omi.toml
│   ├── reson8.toml
│   ├── elevenlabs_scribe.toml
│   ├── gemini_live.toml
│   ├── openai_realtime.toml
│   ├── deepgram.toml
│   └── speechmatics.toml
├── replacements/            # templates, commands and corrections
│   ├── templates_en.txt
│   ├── templates_lt.txt
│   ├── commands_en.txt
│   └── commands_lt.txt
└── vocabularies/            # plain-text .txt word lists
    ├── example_en.txt
    └── example_lt.txt
```

To update the portable version, quit carbonstt and copy `carbonstt.exe` and the `providers` folder from the new zip over the old ones. An installed version keeps its existing provider files; delete the `providers` folder in its data folder and restart to get the new ones.

## Included Realtime WebSocket Providers
- **Soniox** (`stt-rt-v6`; 60+ languages, also mixed, strong in Lithuanian)
- **AssemblyAI** (`assemblyai-stt-3-7-realtime`, `assemblyai-stt-3-7-realtime-agent`; optional medical mode for four languages)
- **Omi Medical** (`omi-medical-2`, `omi-general-1`; made for clinical dictation, best in English)
- **reson8.dev** (`rumble-2`; EU realtime streaming + phrase biasing, 56 languages including Lithuanian)
- **ElevenLabs Scribe** (`scribe_v3_live`)
- **Google Gemini Transcribe Live** (`gemini-transcribe-live-1`, VERBATIM & SMART modes, up to 1,000 terms)
- **OpenAI Realtime Transcription** (`gpt-live-transcribe`)
- **Deepgram** (`nova-3`, `nova-3-medical`; EU endpoint, key terms, separate medical model, Lithuanian with `nova-3`)
- **Speechmatics** (`enhanced`, `standard`; EU endpoint, optional medical domain for ten languages, Lithuanian without medical tuning). **Not yet tested with a real account.**

## Comparing providers
Accuracy depends on your language, vocabulary and microphone, so compare before you choose. [Soniox Compare](https://soniox.com/compare/stt) streams your voice to several providers at once and shows their transcripts side by side. The app links to it under Settings > Providers.

It is made by Soniox, one of the providers compared, but its [source code](https://github.com/soniox/soniox-compare) is public. It may use other models and settings than carbonstt. Your voice goes to all the selected services, so use invented text only.

## Trying providers for free
Most providers let you test before paying. Checked in December 2026; offers change, so confirm on the linked page.

| Provider | Free to try | Card needed |
|---|---|---|
| [Omi](https://omi.health/pricing) | 25 audio hours every month | No |
| [reson8.dev](https://reson8.dev/pricing) | About 8 realtime hours every month | No |
| [Deepgram](https://deepgram.com/pricing) | $200 credit, no expiry | No |
| [Speechmatics](https://www.speechmatics.com/pricing) | $100 credit, valid for 12 months | No |
| [AssemblyAI](https://www.assemblyai.com/pricing) | $50 credit | No |
| [ElevenLabs](https://elevenlabs.io/pricing/api) | 2.5 realtime hours on the free plan | Not stated |
| [Google Gemini](https://aistudio.google.com/docs/pricing) | Free tier with rate limits | Not stated |
| [Soniox](https://soniox.com/pricing), [OpenAI](https://developers.openai.com/api/docs/pricing) | No free offer found | |

**Test with invented text, never confidential data.** Free plans can have different data terms from paid ones. Google may use free-tier content to improve its products, and its [terms](https://aistudio.google.com/docs/terms) do not allow use in clinical practice, paid or free.

These are plain links; carbonstt earns nothing from them.

## Windows Development Setup
1. Install **Visual Studio Build Tools 2022** with the *Desktop development with C++* workload.
2. Install Rust (`winget install Rustlang.Rustup`) and Node.js LTS (`winget install OpenJS.NodeJS.LTS`).
3. Run in dev mode:
   ```powershell
   npm install
   npm run tauri dev
   ```
4. Build or update the portable Windows folder (`dist-portable/carbonstt/`). Settings, history, keys, word lists and templates already in it are kept:
   ```powershell
   .\scripts\pack-portable.ps1
   ```

## macOS
- Build with Xcode Command Line Tools, Rust and Node.js: `npm install`, then `npm run tauri build`.
- Allow **Microphone** when asked, and enable carbonstt under *System Settings > Privacy & Security > Accessibility* so it can insert text. Unsigned builds may need this again after each update.
- Builds are not notarized. If macOS blocks the first launch, use *Privacy & Security > Open Anyway*.
- Hold **Fn** for F-keys, or pick other shortcuts in the Hotkeys tab.
- Settings live in `~/Library/Application Support/carbonstt`. The app runs from the menu bar, without a Dock icon.

## Linux
- Build packages (Debian/Ubuntu): `libwebkit2gtk-4.1-dev libgtk-3-dev librsvg2-dev libayatana-appindicator3-dev libasound2-dev libdbus-1-dev patchelf`, plus Rust and Node.js.
- API keys use the desktop keyring (GNOME Keyring, KWallet). Without one, turn on **Portable secrets** in Behaviour.
- **X11**: hotkeys and automatic paste work as on Windows.
- **Wayland** restricts both:
  - Bind keys in the desktop's keyboard settings to `carbonstt --toggle`, `--commit`, `--discard`, `--reinsert` and `--next-profile`.
  - Automatic insertion needs `wtype` (Sway, Hyprland and similar; it types the text, whatever the clipboard setting) or `ydotool` 1.x with its daemon (GNOME, KDE). Without them the text is put on the clipboard for you to paste.
- Installed packages keep settings in `~/.config/carbonstt`.

## Lietuviškai
**carbonstt** – diktavimo programa kompiuteriui. Paspauskite klavišą, kalbėkite, o tekstas iškart matomas nedideliame lange. Patvirtinus jis įterpiamas į tą programą, kurioje dirbate.

- **Tiesiogiai per geriausius tiekėjus.** Garsas siunčiamas tik jūsų pasirinktam kalbos atpažinimo tiekėjui, naudojant jūsų API raktą. Tarpinių serverių ir carbonstt prenumeratos nėra.
- **Lietuvių kalba.** Ją palaiko Soniox, reson8, ElevenLabs, Google Gemini, Deepgram ir Speechmatics.
- **Savas žodynas.** Įrašykite vardus ir terminus, kurie dažnai atpažįstami klaidingai.
- **Šablonai.** Pasakius „šablonas naujas laiškas“, įterpiamas visas paruoštas tekstas. Pavyzdžius pakeiskite savais.
- **Profiliai.** Tiekėjas, kalba, žodynai ir šablonai perjungiami kartu, pvz., tarp angliškų laiškų ir lietuviškų užrašų.
- **Tekstas nedingsta.** Nutrūkus ryšiui ar nepavykus įterpti, tekstas lieka lange.

**Kaip pradėti:** atsisiųskite programą iš [Releases](https://github.com/carbondx-app/carbonstt/releases), paleiskite ją ir pirmojo paleidimo lange pasirinkite kalbas, tiekėją bei įveskite API raktą. Nustatymus vėliau atidarysite klavišais `Ctrl+Alt+V`. Diktavimas pradedamas ir baigiamas klavišu `F9`.

Bandydami nenaudokite konfidencialių duomenų. Tekstą prieš naudodami visada patikrinkite. Programos langai kol kas tik anglų kalba.

## Contributing
Report problems and ideas under [Issues](https://github.com/carbondx-app/carbonstt/issues). Never include confidential text or API keys. See [`SPEC.md`](SPEC.md) for the architecture and [`CHANGELOG.md`](CHANGELOG.md) for what changed in each version.

## License
[MIT](LICENSE)
