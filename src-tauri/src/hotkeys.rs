//! Global shortcuts. The hook only queues an action; a worker task carries it out.

use crate::config::HotkeyConfig;
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use tauri::{AppHandle, Manager};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};
use tokio::sync::mpsc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Toggle,
    Commit,
    Discard,
    Settings,
    History,
    Quit,
    Reinsert,
    NextProfile,
    HoldStart,
    HoldEnd,
}

impl Action {
    /// Command-line form, e.g. `carbonstt --toggle`, for desktops where the app cannot
    /// register its own shortcuts.
    pub fn from_args(args: &[String]) -> Option<Self> {
        args.iter().find_map(|arg| match arg.as_str() {
            "--toggle" => Some(Self::Toggle),
            "--commit" => Some(Self::Commit),
            "--discard" => Some(Self::Discard),
            "--settings" => Some(Self::Settings),
            "--history" => Some(Self::History),
            "--quit" => Some(Self::Quit),
            "--reinsert" => Some(Self::Reinsert),
            "--next-profile" => Some(Self::NextProfile),
            _ => None,
        })
    }
}

struct Hotkeys {
    queue: mpsc::UnboundedSender<Action>,
    /// Set while the Settings window is recording a new shortcut.
    suspended: AtomicBool,
    /// The overlay has something to commit, discard or dismiss.
    in_use: AtomicBool,
    /// The shortcuts for that are registered.
    held: AtomicBool,
    errors: Mutex<Vec<String>>,
}

/// Keys that may be bound without Ctrl, Alt or Super: they are not used for typing.
fn safe_alone(key: Code) -> bool {
    let name = format!("{key:?}");
    let function_key = name
        .strip_prefix('F')
        .is_some_and(|n| n.parse::<u8>().is_ok());
    function_key || matches!(key, Code::Pause | Code::ScrollLock | Code::Insert)
}

/// Validate the whole set. Empty entries are disabled.
pub fn parse(config: &HotkeyConfig) -> Result<Vec<(Action, Shortcut)>, String> {
    let entries = [
        (Action::Toggle, "Toggle", &config.toggle),
        (Action::Commit, "Commit", &config.commit),
        (Action::Discard, "Discard", &config.discard),
        (Action::Settings, "Settings", &config.settings),
        (Action::History, "History", &config.history),
        (Action::Quit, "Quit", &config.quit),
        (Action::Reinsert, "Insert again", &config.reinsert),
        (Action::HoldStart, "Hold to talk", &config.hold),
        (Action::NextProfile, "Next profile", &config.next_profile),
    ];
    let paste = [Modifiers::CONTROL, Modifiers::SUPER].map(|m| Shortcut::new(Some(m), Code::KeyV));
    let mut parsed: Vec<(Action, &str, Shortcut)> = Vec::new();
    for (action, label, text) in entries {
        let text = text.trim();
        if text.is_empty() {
            continue;
        }
        let shortcut = Shortcut::from_str(text)
            .map_err(|_| format!("{label}: \"{text}\" is not a valid shortcut"))?;
        let strong = Modifiers::CONTROL | Modifiers::ALT | Modifiers::SUPER;
        if !shortcut.mods.intersects(strong) && !safe_alone(shortcut.key) {
            return Err(format!("{label}: \"{text}\" needs Ctrl, Alt or Win/Cmd"));
        }
        if paste.contains(&shortcut) {
            return Err(format!("{label}: \"{text}\" is reserved for pasting"));
        }
        if let Some((_, other, _)) = parsed.iter().find(|(_, _, s)| *s == shortcut) {
            return Err(format!("{label} and {other} use the same shortcut"));
        }
        parsed.push((action, label, shortcut));
    }
    Ok(parsed.into_iter().map(|(a, _, s)| (a, s)).collect())
}

/// Configs saved before a shortcut existed get its default on load. If that clashes with a
/// key the user already bound, disable it rather than have the whole set rejected.
pub fn drop_conflicting_defaults(config: &mut HotkeyConfig) {
    // Newest shortcut first; both only if neither alone is enough.
    for (reinsert, history) in [(true, false), (false, true), (true, true)] {
        if parse(config).is_ok() {
            return;
        }
        let mut without = config.clone();
        if reinsert {
            without.reinsert.clear();
        }
        if history {
            without.history.clear();
        }
        if parse(&without).is_ok() {
            *config = without;
        }
    }
}

/// Create the action queue. `handle` runs on the async runtime and must not block.
pub fn init(app: &AppHandle, handle: impl Fn(&AppHandle, Action) + Send + 'static) {
    let (queue, mut actions) = mpsc::unbounded_channel();
    app.manage(Hotkeys {
        queue,
        suspended: AtomicBool::new(false),
        in_use: AtomicBool::new(false),
        held: AtomicBool::new(false),
        errors: Mutex::new(Vec::new()),
    });
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        while let Some(action) = actions.recv().await {
            handle(&app, action);
        }
    });
}

const RELEASE_AFTER: std::time::Duration = std::time::Duration::from_secs(1);

/// Whether the shortcut does nothing while idle. Other applications can then use its key.
fn only_in_use(action: Action) -> bool {
    matches!(action, Action::Commit | Action::Discard)
}

fn bind(app: &AppHandle, action: Action, shortcut: Shortcut) -> Result<(), String> {
    let queue = app.state::<Hotkeys>().queue.clone();
    app.global_shortcut()
        .on_shortcut(shortcut, move |_, _, event| {
            let _ = match (event.state, action) {
                (ShortcutState::Pressed, _) => queue.send(action),
                (ShortcutState::Released, Action::HoldStart) => queue.send(Action::HoldEnd),
                _ => Ok(()),
            };
        })
        .map_err(|err| format!("{action:?} ({shortcut}): {err}"))
}

/// Take or release the shortcuts that only act on a dictation.
pub fn set_in_use(app: &AppHandle, in_use: bool) {
    let Some(state) = app.try_state::<Hotkeys>() else {
        return;
    };
    state.in_use.store(in_use, Ordering::SeqCst);
    if state.held.load(Ordering::SeqCst) == in_use {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if !in_use {
            // The key may still be down. Its repeats must not reach the other application.
            tokio::time::sleep(RELEASE_AFTER).await;
        }
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || match_use(&handle));
    });
}

/// Runs on the main thread, as all other registrations do, so they cannot overlap.
fn match_use(app: &AppHandle) {
    let state = app.state::<Hotkeys>();
    let in_use = state.in_use.load(Ordering::SeqCst);
    if state.suspended.load(Ordering::SeqCst) || state.held.swap(in_use, Ordering::SeqCst) == in_use {
        return;
    }
    let config = app.state::<crate::AppState>().config.lock().unwrap().hotkeys.clone();
    for (action, shortcut) in parse(&config).unwrap_or_default() {
        if !only_in_use(action) {
            continue;
        }
        let result = if in_use {
            bind(app, action, shortcut)
        } else {
            app.global_shortcut().unregister(shortcut).map_err(|e| e.to_string())
        };
        if let Err(err) = result {
            tracing::warn!("Could not change a hotkey: {err}");
        }
    }
}

/// Replace all registrations. Returns one message per shortcut that could not be taken,
/// typically because another application owns it.
pub fn register(app: &AppHandle, config: &HotkeyConfig) -> Vec<String> {
    let state = app.state::<Hotkeys>();
    let shortcuts = app.global_shortcut();
    let in_use = state.in_use.load(Ordering::SeqCst);
    state.held.store(in_use, Ordering::SeqCst);
    let mut errors = Vec::new();
    if let Err(err) = shortcuts.unregister_all() {
        tracing::warn!("Could not unregister hotkeys: {err}");
    }
    match parse(config) {
        Ok(bindings) => {
            for (action, shortcut) in bindings {
                // Taken even while idle, to find out whether another application owns it.
                if let Err(err) = bind(app, action, shortcut) {
                    errors.push(err);
                } else if only_in_use(action) && !in_use {
                    if let Err(err) = shortcuts.unregister(shortcut) {
                        tracing::warn!("Could not release {shortcut}: {err}");
                    }
                }
            }
        }
        Err(err) => errors.push(err),
    }
    for err in &errors {
        tracing::warn!("Hotkey not registered: {err}");
    }
    state.suspended.store(false, Ordering::SeqCst);
    *state.errors.lock().unwrap() = errors.clone();
    errors
}

pub fn errors(app: &AppHandle) -> Vec<String> {
    app.state::<Hotkeys>().errors.lock().unwrap().clone()
}

/// Release every shortcut so the keys can be typed into the capture box.
pub fn suspend(app: &AppHandle) {
    app.state::<Hotkeys>()
        .suspended
        .store(true, Ordering::SeqCst);
    if let Err(err) = app.global_shortcut().unregister_all() {
        tracing::warn!("Could not unregister hotkeys: {err}");
    }
}

pub fn resume(app: &AppHandle, config: &HotkeyConfig) {
    if app.state::<Hotkeys>().suspended.load(Ordering::SeqCst) {
        register(app, config);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(toggle: &str, commit: &str) -> HotkeyConfig {
        HotkeyConfig {
            toggle: toggle.into(),
            commit: commit.into(),
            discard: String::new(),
            settings: String::new(),
            history: String::new(),
            quit: String::new(),
            reinsert: String::new(),
            hold: String::new(),
            next_profile: String::new(),
        }
    }

    #[test]
    fn reads_action_from_arguments() {
        let args = |a: &str| vec!["carbonstt".to_string(), a.to_string()];
        assert_eq!(Action::from_args(&args("--toggle")), Some(Action::Toggle));
        assert_eq!(Action::from_args(&args("--other")), None);
    }

    #[test]
    fn defaults_are_valid() {
        assert_eq!(parse(&HotkeyConfig::default()).unwrap().len(), 7);
    }

    #[test]
    fn new_default_keys_yield_to_existing_binding() {
        let mut old: HotkeyConfig =
            serde_json::from_str(r#"{"toggle": "Ctrl+Alt+KeyH"}"#).unwrap();
        drop_conflicting_defaults(&mut old);
        assert_eq!((old.history.as_str(), old.reinsert.as_str()), ("", "Ctrl+F9"));
        assert_eq!(parse(&old).unwrap().len(), 6);

        let mut old: HotkeyConfig =
            serde_json::from_str(r#"{"toggle": "Ctrl+F9", "commit": "Ctrl+Alt+KeyH"}"#).unwrap();
        drop_conflicting_defaults(&mut old);
        assert_eq!((old.history.as_str(), old.reinsert.as_str()), ("", ""));
        assert_eq!(parse(&old).unwrap().len(), 5);

        let mut fresh = HotkeyConfig::default();
        drop_conflicting_defaults(&mut fresh);
        assert_eq!(fresh.history, "Ctrl+Alt+H");
    }

    #[test]
    fn accepts_browser_key_codes_and_skips_blank() {
        let parsed = parse(&config("Ctrl+Alt+KeyD", "")).unwrap();
        assert_eq!(parsed.len(), 1);
        assert!(parse(&config("Super+Digit1", "Shift+F13")).is_ok());
    }

    #[test]
    fn rejects_duplicates_typing_keys_and_paste() {
        assert!(parse(&config("Ctrl+Alt+V", "Alt+Ctrl+KeyV")).is_err());
        assert!(parse(&config("KeyA", "")).is_err());
        assert!(parse(&config("Shift+KeyA", "")).is_err());
        assert!(parse(&config("Ctrl+V", "")).is_err());
        assert!(parse(&config("Ctrl+Nope", "")).is_err());
    }
}
