use crate::history::{EntryStatus, HistoryMode};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use tauri::State;

pub const APP_NAME: &str = "carbonstt";
pub const KEYRING_SERVICE: &str = "carbonstt";
pub const HISTORY_LIMIT: usize = 50;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct HotkeyConfig {
    pub toggle: String,
    pub commit: String,
    pub discard: String,
    pub settings: String,
    pub history: String,
    pub quit: String,
    pub reinsert: String,
    /// Dictate while held, for a key or a foot pedal.
    pub hold: String,
    pub next_profile: String,
}

impl Default for HotkeyConfig {
    fn default() -> Self {
        Self {
            toggle: "F9".into(),
            commit: "F10".into(),
            discard: "F8".into(),
            settings: "Ctrl+Alt+V".into(),
            history: "Ctrl+Alt+H".into(),
            quit: "Ctrl+Shift+Q".into(),
            reinsert: "Ctrl+F9".into(),
            hold: String::new(),
            next_profile: String::new(),
        }
    }
}

/// Type or paste in windows that match. An empty field matches anything.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppRule {
    /// Program file name, such as `mstsc.exe`.
    pub app: String,
    /// Part of the window title.
    pub title: String,
    pub type_text: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub name: String,
    pub provider: String,
    /// Value of the provider's own language setting.
    pub language: Option<serde_json::Value>,
    pub vocabularies: Vec<String>,
    pub replacements: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub active_provider: String,
    pub providers: HashMap<String, HashMap<String, serde_json::Value>>,
    pub active_vocabularies: Vec<String>,
    pub portable_secrets: bool,
    pub input_device: String,
    pub input_device_hostapi: String,
    pub use_clipboard: bool,
    pub restore_clipboard: bool,
    pub append_space: bool,
    pub wait_for_final: bool,
    pub show_overlay: bool,
    pub overlay_position: String,
    pub overlay_remember_geometry: bool,
    pub overlay_geometry: String,
    pub overlay_auto_hide: bool,
    pub overlay_opacity: u8,
    /// Small moving bars while recording. The "no sound" warning does not depend on it.
    pub overlay_level: bool,
    /// Recording time in the status.
    pub overlay_timer: bool,
    pub debug_logging: bool,
    pub history_mode: HistoryMode,
    /// Wait before pasting, after the hotkey is released.
    pub paste_delay_ms: u32,
    /// Time the target gets to read the clipboard before it is restored.
    pub restore_delay_ms: u32,
    /// Stop when no new text arrives for this long. 0 turns it off.
    pub idle_stop_secs: u32,
    /// Longest dictation. 0 turns it off.
    pub max_minutes: u32,
    pub hotkeys: HotkeyConfig,
    pub active_replacements: Vec<String>,
    /// Said before a template name; several are separated by commas.
    pub template_words: String,
    pub template_auto_commit: bool,
    /// Also when other text was said before the template.
    pub template_commit_after_text: bool,
    /// The first match decides; otherwise `use_clipboard` does.
    pub app_rules: Vec<AppRule>,
    pub sounds: bool,
    /// Show the state of the dictation on the tray icon.
    pub tray_status: bool,
    /// Neutral codes, most important first.
    pub languages: Vec<String>,
    pub profiles: Vec<Profile>,
    pub active_profile: String,
    pub overlay_font_size: u8,
    pub overlay_accent: String,
    pub overlay_text_color: String,
    pub overlay_background: String,
    pub overlay_compact: bool,
    pub statistics: bool,
    /// Words per minute, to estimate the time saved.
    pub typing_wpm: u32,
    pub setup_done: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            active_provider: "soniox".into(),
            providers: HashMap::new(),
            active_vocabularies: Vec::new(),
            portable_secrets: false,
            input_device: String::new(),
            input_device_hostapi: String::new(),
            use_clipboard: true,
            restore_clipboard: true,
            append_space: true,
            wait_for_final: true,
            show_overlay: true,
            overlay_position: "bottom".into(),
            overlay_remember_geometry: false,
            overlay_geometry: String::new(),
            overlay_auto_hide: true,
            overlay_opacity: 92,
            overlay_level: false,
            overlay_timer: false,
            debug_logging: false,
            history_mode: HistoryMode::Keep,
            paste_delay_ms: 80,
            restore_delay_ms: 200,
            idle_stop_secs: 120,
            max_minutes: 15,
            hotkeys: HotkeyConfig::default(),
            active_replacements: vec!["templates_en.txt".into(), "templates_lt.txt".into()],
            template_words: "template, šablonas, šabloną".into(),
            template_auto_commit: true,
            template_commit_after_text: false,
            app_rules: Vec::new(),
            sounds: false,
            tray_status: true,
            languages: vec!["en".into()],
            profiles: Vec::new(),
            active_profile: String::new(),
            overlay_font_size: 15,
            overlay_accent: DEFAULT_ACCENT.into(),
            overlay_text_color: DEFAULT_TEXT.into(),
            overlay_background: DEFAULT_BACKGROUND.into(),
            overlay_compact: false,
            statistics: true,
            typing_wpm: 40,
            setup_done: false,
        }
    }
}

const DEFAULT_ACCENT: &str = "#F0A468";
const DEFAULT_TEXT: &str = "#F3F4F6";
const DEFAULT_BACKGROUND: &str = "#0E1013";

fn is_hex_color(text: &str) -> bool {
    text.strip_prefix('#')
        .is_some_and(|hex| hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit()))
}

impl AppConfig {
    /// Bring hand-edited or typed numbers into range.
    pub fn clamp(&mut self) {
        self.overlay_opacity = self.overlay_opacity.clamp(10, 100);
        self.paste_delay_ms = self.paste_delay_ms.min(2000);
        self.restore_delay_ms = self.restore_delay_ms.clamp(50, 5000);
        if self.idle_stop_secs != 0 {
            self.idle_stop_secs = self.idle_stop_secs.clamp(15, 3600);
        }
        self.max_minutes = self.max_minutes.min(240);
        self.overlay_font_size = self.overlay_font_size.clamp(11, 28);
        self.typing_wpm = self.typing_wpm.clamp(5, 200);
        for (color, default) in [
            (&mut self.overlay_accent, DEFAULT_ACCENT),
            (&mut self.overlay_text_color, DEFAULT_TEXT),
            (&mut self.overlay_background, DEFAULT_BACKGROUND),
        ] {
            if !is_hex_color(color) {
                *color = default.into();
            }
        }
        if self.template_words.split(',').all(|w| w.trim().is_empty()) {
            self.template_words = Self::default().template_words;
        }
        self.app_rules
            .retain(|r| !r.app.trim().is_empty() || !r.title.trim().is_empty());
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub time: String,
    pub provider: String,
    pub text: String,
    #[serde(default)]
    pub status: EntryStatus,
}

fn is_dir_writable(dir: &Path) -> bool {
    let probe = dir.join(".carbonstt_write_test");
    if fs::write(&probe, b"").is_ok() {
        let _ = fs::remove_file(&probe);
        true
    } else {
        false
    }
}

/// Portable-first root directory resolver:
/// 1. If `providers/` exists next to the executable (portable release) AND the folder is writable -> use exe_dir.
/// 2. During `cargo tauri dev`, walk up from `src-tauri/target/debug` to find repo root containing `providers/`.
/// 3. If exe_dir is writable (fresh portable unpack), use exe_dir.
/// 4. Fallback to OS config dir (`%APPDATA%/carbonstt` or `~/.config/carbonstt`) when installed in a read-only location.
pub fn app_data_dir() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        // Writing inside a macOS bundle would break its signature.
        let in_bundle = exe.to_string_lossy().contains(".app/Contents/MacOS");
        if let Some(exe_dir) = exe.parent().filter(|_| !in_bundle) {
            // Dev builds get a copy of the bundled resources beside the binary;
            // the files being edited are the ones in the repo.
            if cfg!(debug_assertions) {
                if let Some(repo) = exe_dir
                    .ancestors()
                    .take(5)
                    .find(|p| p.join("src-tauri").is_dir() && p.join("providers").is_dir())
                {
                    return repo.to_path_buf();
                }
            }
            // Case 1: Portable folder (providers/ right beside carbonstt.exe)
            if exe_dir.join("providers").is_dir() && is_dir_writable(exe_dir) {
                return exe_dir.to_path_buf();
            }
            // Case 2: Cargo dev build (`.../src-tauri/target/debug/carbonstt.exe`)
            if let Some(anc) = exe_dir.ancestors().take(5).find(|p| p.join("providers").is_dir()) {
                if is_dir_writable(anc) {
                    return anc.to_path_buf();
                }
            }
            // Case 3: Writable exe directory (fresh portable drop)
            if is_dir_writable(exe_dir) {
                return exe_dir.to_path_buf();
            }
        }
    }

    let base = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
    let dir = base.join(APP_NAME);
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn config_path_in(data_dir: &Path) -> PathBuf {
    data_dir.join("config.json")
}

pub fn history_path_in(data_dir: &Path) -> PathBuf {
    data_dir.join("history.json")
}

pub fn secrets_path_in(data_dir: &Path) -> PathBuf {
    data_dir.join("secrets.json")
}

pub fn providers_dir_in(data_dir: &Path) -> PathBuf {
    let dir = data_dir.join("providers");
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn replacements_dir_in(data_dir: &Path) -> PathBuf {
    let dir = data_dir.join("replacements");
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn vocabularies_dir_in(data_dir: &Path) -> PathBuf {
    let dir = data_dir.join("vocabularies");
    let _ = fs::create_dir_all(&dir);
    dir
}

/// These files hold dictations and keys, so other users of the computer must not read them.
fn write_private(path: &Path, content: &str) -> std::io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    std::io::Write::write_all(&mut options.open(path)?, content.as_bytes())
}

pub(crate) fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension("json.tmp");
    let json = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    write_private(&tmp, &json).map_err(|e| e.to_string())?;

    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        e.to_string()
    })
}

/// Also returns a message if the file was damaged. It is then kept under another name, because
/// the next change would overwrite it with the defaults.
pub fn load_config_from(data_dir: &Path) -> (AppConfig, Option<String>) {
    let path = config_path_in(data_dir);
    let raw = match fs::read_to_string(&path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return (AppConfig::default(), None);
        }
        Err(err) => return (AppConfig::default(), Some(set_aside(&path, &err.to_string()))),
    };
    match serde_json::from_str::<AppConfig>(raw.trim_start_matches('\u{feff}')) {
        Ok(mut cfg) => {
            cfg.clamp();
            // Set up before the first-launch guide existed.
            cfg.setup_done |= !raw.contains("\"setup_done\"");
            crate::hotkeys::drop_conflicting_defaults(&mut cfg.hotkeys);
            (cfg, None)
        }
        Err(err) => (AppConfig::default(), Some(set_aside(&path, &err.to_string()))),
    }
}

fn set_aside(path: &Path, problem: &str) -> String {
    let time = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let kept = path.with_file_name(format!("config.damaged-{time}.json"));
    let result = match fs::rename(path, &kept) {
        Ok(()) => format!("kept as {}", kept.display()),
        Err(err) => format!("could not be renamed: {err}"),
    };
    format!("Using default settings: config.json is damaged ({problem}) and was {result}")
}

pub fn save_config_to(data_dir: &Path, cfg: &AppConfig) -> Result<(), String> {
    write_json_atomic(&config_path_in(data_dir), cfg)
}

pub fn load_history_from(data_dir: &Path) -> Vec<HistoryEntry> {
    let path = history_path_in(data_dir);
    let Ok(raw) = fs::read_to_string(&path) else {
        return Vec::new();
    };
    match serde_json::from_str::<Vec<HistoryEntry>>(&raw) {
        Ok(mut entries) => {
            entries.truncate(HISTORY_LIMIT);
            entries
        }
        Err(err) => {
            // The error itself can quote dictated text.
            let (line, column) = (err.line(), err.column());
            tracing::warn!("Failed to parse {:?} at {}:{}", path, line, column);
            Vec::new()
        }
    }
}

pub fn save_history_to(data_dir: &Path, entries: &[HistoryEntry]) -> Result<(), String> {
    let limited = if entries.len() > HISTORY_LIMIT {
        &entries[..HISTORY_LIMIT]
    } else {
        entries
    };
    write_json_atomic(&history_path_in(data_dir), &limited)
}

/// Also removes what an interrupted write may have left behind.
pub fn delete_history_in(data_dir: &Path) -> Result<(), String> {
    let path = history_path_in(data_dir);
    for file in [path.with_extension("json.tmp"), path] {
        match fs::remove_file(&file) {
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => {
                return Err(format!("Could not delete {}: {err}", file.display()));
            }
            _ => {}
        }
    }
    Ok(())
}

fn secret_key(provider_id: &str, field_key: &str) -> String {
    format!("{provider_id}.{field_key}")
}

/// A damaged file is an error, so that saving one key cannot erase the others.
fn load_portable_secrets(data_dir: &Path) -> Result<HashMap<String, String>, String> {
    let raw = match fs::read_to_string(secrets_path_in(data_dir)) {
        Ok(raw) => raw,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(HashMap::new()),
        Err(err) => return Err(format!("Could not read secrets.json: {err}")),
    };
    // Only the position: the error itself can quote a key.
    serde_json::from_str(raw.trim_start_matches('\u{feff}')).map_err(|err| {
        format!("secrets.json is damaged at line {}. Correct or delete it", err.line())
    })
}

fn save_portable_secrets(data_dir: &Path, map: &HashMap<String, String>) -> Result<(), String> {
    write_json_atomic(&secrets_path_in(data_dir), map)
}

/// Read a secret from local `secrets.json` (when `portable_secrets` is true) or OS keyring.
pub fn get_secret_for(
    data_dir: &Path,
    portable_secrets: bool,
    provider_id: &str,
    field_key: &str,
) -> Result<Option<String>, String> {
    if portable_secrets {
        let map = load_portable_secrets(data_dir)?;
        let key = secret_key(provider_id, field_key);
        return Ok(map.get(&key).filter(|v| !v.is_empty()).cloned());
    }
    get_secret(provider_id, field_key)
}

/// Write (or delete if blank) a secret to local `secrets.json` (when `portable_secrets` is true)
/// or OS keyring.
pub fn set_secret_for(
    data_dir: &Path,
    portable_secrets: bool,
    provider_id: &str,
    field_key: &str,
    value: &str,
) -> Result<(), String> {
    if portable_secrets {
        let mut map = load_portable_secrets(data_dir)?;
        let key = secret_key(provider_id, field_key);
        let trimmed = value.trim();
        if trimmed.is_empty() {
            map.remove(&key);
        } else {
            map.insert(key, trimmed.to_string());
        }
        return save_portable_secrets(data_dir, &map);
    }
    set_secret(provider_id, field_key, value)
}

pub fn get_secret(provider_id: &str, field_key: &str) -> Result<Option<String>, String> {
    let user = secret_key(provider_id, field_key);
    let entry = keyring::Entry::new(KEYRING_SERVICE, &user).map_err(keyring_error)?;
    match entry.get_password() {
        Ok(secret) => Ok(Some(secret)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(keyring_error(e)),
    }
}

fn keyring_error(err: keyring::Error) -> String {
    if cfg!(target_os = "linux") {
        format!("No system keyring. Turn on Portable secrets in Behaviour ({err})")
    } else {
        err.to_string()
    }
}

pub fn set_secret(provider_id: &str, field_key: &str, value: &str) -> Result<(), String> {
    let user = secret_key(provider_id, field_key);
    let entry = keyring::Entry::new(KEYRING_SERVICE, &user).map_err(keyring_error)?;
    if value.trim().is_empty() {
        let _ = entry.delete_credential();
        Ok(())
    } else {
        entry.set_password(value.trim()).map_err(keyring_error)
    }
}

/// Copy the bundled manifests and word lists into a data folder that has none, as after
/// installing to a read-only location. Existing folders with files are left alone.
pub fn seed_defaults(resource_dir: &Path, data_dir: &Path) {
    for name in ["providers", "vocabularies", "replacements"] {
        let (from, to) = (resource_dir.join(name), data_dir.join(name));
        let has_files = fs::read_dir(&to).is_ok_and(|mut entries| entries.next().is_some());
        let Ok(entries) = fs::read_dir(&from) else {
            continue;
        };
        if has_files || fs::create_dir_all(&to).is_err() {
            continue;
        }
        for entry in entries.flatten().filter(|e| e.path().is_file()) {
            if let Err(err) = fs::copy(entry.path(), to.join(entry.file_name())) {
                tracing::warn!("Could not copy default {:?}: {}", entry.path(), err);
            }
        }
    }
}

/// Move stored secrets between the OS keychain and `secrets.json`. `keys` are
/// `(provider_id, field_key)` pairs. Nothing is removed unless every copy succeeded.
pub fn migrate_secrets(
    data_dir: &Path,
    to_portable: bool,
    keys: &[(String, String)],
) -> Result<(), String> {
    let mut moved = Vec::new();
    for (provider, field) in keys {
        let stored = match get_secret_for(data_dir, !to_portable, provider, field) {
            // Many Linux systems have no keyring service; portable secrets are the way out.
            Err(err) if to_portable && cfg!(target_os = "linux") => {
                tracing::warn!("Keyring unavailable, starting with no stored keys: {err}");
                None
            }
            other => other?,
        };
        if let Some(value) = stored {
            set_secret_for(data_dir, to_portable, provider, field, &value)?;
            moved.push((provider, field));
        }
    }
    for (provider, field) in moved {
        if let Err(err) = set_secret_for(data_dir, !to_portable, provider, field, "") {
            tracing::warn!("Could not remove the old copy of {provider}.{field}: {err}");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("carbonstt-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn seeds_only_empty_folders() {
        let (resources, data) = (temp_dir(), temp_dir());
        for name in ["providers", "vocabularies"] {
            fs::create_dir_all(resources.join(name)).unwrap();
            fs::write(resources.join(name).join("default"), "new").unwrap();
        }
        fs::create_dir_all(data.join("vocabularies")).unwrap();
        fs::write(data.join("vocabularies").join("mine"), "keep").unwrap();
        seed_defaults(&resources, &data);
        assert!(data.join("providers").join("default").is_file());
        assert!(!data.join("vocabularies").join("default").exists());
        let _ = (fs::remove_dir_all(resources), fs::remove_dir_all(data));
    }

    #[test]
    fn a_damaged_config_is_kept_and_a_byte_order_mark_is_accepted() {
        let dir = temp_dir();
        assert!(load_config_from(&dir).1.is_none());
        let path = config_path_in(&dir);
        fs::write(&path, "\u{feff}{\"active_provider\": \"omi\"}").unwrap();
        let (cfg, problem) = load_config_from(&dir);
        assert_eq!((cfg.active_provider.as_str(), problem), ("omi", None));

        fs::write(&path, "{\"active_provider\": \"omi\",").unwrap();
        assert!(load_config_from(&dir).1.is_some());
        save_config_to(&dir, &AppConfig::default()).unwrap();
        let kept = fs::read_dir(&dir).unwrap().flatten().find(|e| {
            e.file_name().to_string_lossy().starts_with("config.damaged-")
        });
        assert!(fs::read_to_string(kept.unwrap().path()).unwrap().contains("omi"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_damaged_secrets_file_is_not_overwritten() {
        let dir = temp_dir();
        let damaged = "{\"soniox.api_key\": \"secret-value\"";
        fs::write(secrets_path_in(&dir), damaged).unwrap();
        let err = set_secret_for(&dir, true, "omi", "api_key", "new").unwrap_err();
        assert!(!err.contains("secret-value"));
        assert!(get_secret_for(&dir, true, "soniox", "api_key").is_err());
        assert_eq!(fs::read_to_string(secrets_path_in(&dir)).unwrap(), damaged);
        let _ = fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[test]
    fn files_are_readable_by_the_user_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_dir();
        save_history_to(&dir, &[]).unwrap();
        let mode = fs::metadata(history_path_in(&dir)).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        let _ = fs::remove_dir_all(dir);
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn secrets_move_both_ways() {
        let dir = temp_dir();
        let id = format!("test-{}", uuid::Uuid::new_v4());
        let keys = [(id.clone(), "api_key".to_string())];
        set_secret(&id, "api_key", "value").unwrap();
        migrate_secrets(&dir, true, &keys).unwrap();
        assert_eq!(get_secret(&id, "api_key").unwrap(), None);
        assert_eq!(get_secret_for(&dir, true, &id, "api_key").unwrap().as_deref(), Some("value"));
        migrate_secrets(&dir, false, &keys).unwrap();
        let read = get_secret(&id, "api_key").unwrap();
        set_secret(&id, "api_key", "").unwrap();
        assert_eq!(read.as_deref(), Some("value"));
        assert_eq!(get_secret_for(&dir, true, &id, "api_key").unwrap(), None);
        let _ = fs::remove_dir_all(dir);
    }

    /// Guards against keyring's in-memory mock store, used when no backend feature is enabled.
    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn keyring_persists_across_entries() {
        let id = format!("test-{}", uuid::Uuid::new_v4());
        set_secret(&id, "api_key", "value").unwrap();
        let read = get_secret(&id, "api_key");
        set_secret(&id, "api_key", "").unwrap();
        assert_eq!(read.unwrap().as_deref(), Some("value"));
    }
}

#[tauri::command]
pub fn get_config(state: State<'_, crate::AppState>) -> AppConfig {
    state.config.lock().unwrap().clone()
}
