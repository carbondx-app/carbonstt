pub mod audio;
pub mod config;
pub mod history;
pub mod hotkeys;
pub mod inject;
pub mod logging;
pub mod platform;
pub mod profiles;
pub mod provider;
pub mod replace;
pub mod session;
pub mod sound;
pub mod stats;
pub mod tray;
pub mod vocab;

use config::{AppConfig, AppRule, HotkeyConfig};
use history::{EntryStatus, History};
use base64::Engine as _;
use provider::generic_ws::{self, ConnectionPlan};
use provider::settings::{self, Values};
use provider::{load_manifests, ProviderManifest, ProviderSummary};
use serde::Serialize;
use session::{CommitTemplates, DictationEngine, Limits, SessionConfig, SessionState, StatusPayload, UiEvent};
use sound::Cue;
use stats::Stats;
use tray::TrayStatus;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, RunEvent, Runtime, State, WindowEvent};

const MENU_SETTINGS: &str = "settings";
const MENU_OPEN_APP_FOLDER: &str = "open_app_folder";
const MENU_OPEN_PROVIDERS_FOLDER: &str = "open_providers_folder";
const MENU_OPEN_VOCABULARIES_FOLDER: &str = "open_vocabularies_folder";
const MENU_RELOAD_PROVIDERS: &str = "reload_providers";
const MENU_QUIT: &str = "quit";
const MENU_COPY_LAST: &str = "copy_last";
/// Followed by the profile name.
const MENU_PROFILE: &str = "profile:";
const TRAY_ID: &str = "carbonstt-tray";

pub struct AppState {
    pub data_dir: PathBuf,
    config_problem: Option<String>,
    pub config: Mutex<AppConfig>,
    pub manifests: Mutex<Vec<ProviderManifest>>,
    pub engine: DictationEngine,
    pub history: Arc<History>,
    pub stats: Stats,
    /// The hold-to-talk key started the running dictation.
    holding: AtomicBool,
    tray_status: Mutex<TrayStatus>,
}

#[derive(Debug, Clone, Serialize)]
pub struct OverlayPrefs {
    pub opacity: u8,
    pub show_level: bool,
    pub show_timer: bool,
    pub font_size: u8,
    pub accent: String,
    pub text_color: String,
    pub background: String,
    pub compact: bool,
    /// Empty with fewer than two profiles: there is nothing to tell apart.
    pub profile: String,
    pub position: String,
    pub remember_geometry: bool,
    pub geometry: String,
    pub show_overlay: bool,
    pub active_provider: String,
    pub provider_name: String,
    pub hotkeys: HotkeyConfig,
    pub data_dir: String,
}

fn build_app_menu<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<Menu<R>> {
    let (profiles, active) = app
        .try_state::<AppState>()
        .map(|state| {
            let cfg = state.config.lock().unwrap();
            let names: Vec<String> = cfg.profiles.iter().map(|p| p.name.clone()).collect();
            (names, cfg.active_profile.clone())
        })
        .unwrap_or_default();
    let settings = MenuItem::with_id(app, MENU_SETTINGS, "Settings...", true, None::<&str>)?;
    let copy_last = MenuItem::with_id(app, MENU_COPY_LAST, "Copy Last Dictation", true, None::<&str>)?;
    let sep1 = PredefinedMenuItem::separator(app)?;
    let open_app = MenuItem::with_id(
        app,
        MENU_OPEN_APP_FOLDER,
        "Open App Folder",
        true,
        None::<&str>,
    )?;
    let open_providers = MenuItem::with_id(
        app,
        MENU_OPEN_PROVIDERS_FOLDER,
        "Open Providers Folder",
        true,
        None::<&str>,
    )?;
    let open_vocab = MenuItem::with_id(
        app,
        MENU_OPEN_VOCABULARIES_FOLDER,
        "Open Vocabularies Folder",
        true,
        None::<&str>,
    )?;
    let sep2 = PredefinedMenuItem::separator(app)?;
    let reload = MenuItem::with_id(
        app,
        MENU_RELOAD_PROVIDERS,
        "Reload Providers",
        true,
        None::<&str>,
    )?;
    let sep3 = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(app, MENU_QUIT, "Quit", true, None::<&str>)?;

    let menu = Menu::with_items(
        app,
        &[
            &settings,
            &copy_last,
            &sep1,
            &open_app,
            &open_providers,
            &open_vocab,
            &sep2,
            &reload,
            &sep3,
            &quit,
        ],
    )?;
    if !profiles.is_empty() {
        let submenu = Submenu::new(app, "Profile", true)?;
        for name in profiles {
            let id = format!("{MENU_PROFILE}{name}");
            let checked = name == active;
            submenu.append(&CheckMenuItem::with_id(app, id, &name, true, checked, None::<&str>)?)?;
        }
        menu.insert(&submenu, 1)?;
    }
    Ok(menu)
}

/// Show the current profiles in the tray menu.
pub(crate) fn refresh_tray_menu(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let updated = build_app_menu(&handle).and_then(|menu| match handle.tray_by_id(TRAY_ID) {
            Some(tray) => tray.set_menu(Some(menu)),
            None => Ok(()),
        });
        if let Err(err) = updated {
            tracing::warn!("Could not update the tray menu: {err}");
        }
    });
}

fn open_settings_window(app: &AppHandle) -> Result<(), String> {
    if let Some(win) = app.get_webview_window("settings") {
        if !win.is_visible().unwrap_or(true) {
            let _ = app.emit("settings://opened", ());
        }
        let _ = win.unminimize();
        win.show().map_err(|e| e.to_string())?;
        win.set_focus().map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn open_history(app: &AppHandle) -> Result<(), String> {
    open_settings_window(app)?;
    app.emit("settings://tab", "history")
        .map_err(|e| e.to_string())
}

fn open_folder_target(app: &AppHandle, target: &str) -> Result<(), String> {
    let state = app.state::<AppState>();
    let path = match target {
        "" | "app" => state.data_dir.clone(),
        "providers" => config::providers_dir_in(&state.data_dir),
        "vocabularies" => config::vocabularies_dir_in(&state.data_dir),
        "replacements" => config::replacements_dir_in(&state.data_dir),
        other => return Err(format!("Unknown folder target: {other}")),
    };
    platform::open_path_in_file_manager(&path)
}

fn reload_providers_inner(app: &AppHandle) -> usize {
    let state = app.state::<AppState>();
    let dir = config::providers_dir_in(&state.data_dir);
    let loaded = load_manifests(&[dir.as_path()]);
    let count = loaded.len();
    *state.manifests.lock().unwrap() = loaded;
    let _ = app.emit("providers://reloaded", count);
    let _ = app.emit("overlay://css", ());
    publish_overlay_prefs(app);
    tracing::info!("Reloaded {} provider manifest(s) from {:?}", count, dir);
    count
}

fn handle_menu_event(app: &AppHandle, id: &str) {
    match id {
        MENU_SETTINGS => {
            if let Err(err) = open_settings_window(app) {
                tracing::warn!("Failed to open settings window: {}", err);
            }
        }
        MENU_OPEN_APP_FOLDER => {
            if let Err(err) = open_folder_target(app, "app") {
                tracing::warn!("Failed to open app folder: {}", err);
            }
        }
        MENU_OPEN_PROVIDERS_FOLDER => {
            if let Err(err) = open_folder_target(app, "providers") {
                tracing::warn!("Failed to open providers folder: {}", err);
            }
        }
        MENU_OPEN_VOCABULARIES_FOLDER => {
            if let Err(err) = open_folder_target(app, "vocabularies") {
                tracing::warn!("Failed to open vocabularies folder: {}", err);
            }
        }
        MENU_COPY_LAST => {
            let app = app.clone();
            tauri::async_runtime::spawn(async move { copy_last_dictation(&app).await });
        }
        MENU_RELOAD_PROVIDERS => {
            reload_providers_inner(app);
        }
        MENU_QUIT => {
            app.exit(0);
        }
        id if id.starts_with(MENU_PROFILE) => {
            if let Err(err) = profiles::switch(app, &id[MENU_PROFILE.len()..]) {
                app.state::<AppState>().engine.report(err, false);
                refresh_tray_menu(app);
            }
        }
        _ => {}
    }
}

#[tauri::command]
fn list_providers(state: State<'_, AppState>) -> Vec<ProviderSummary> {
    let cfg = state.config.lock().unwrap().clone();
    state
        .manifests
        .lock()
        .unwrap()
        .iter()
        .map(|m| {
            let mut summary = ProviderSummary::from(m);
            summary.active = m.id == cfg.active_provider;
            summary
        })
        .collect()
}

#[derive(Debug, Serialize)]
pub struct ProviderSettings {
    pub values: Values,
    /// Set when a stored secret could not be read; that field is left out of `values`.
    pub secret_error: Option<String>,
}

fn find_manifest(state: &AppState, id: &str) -> Result<ProviderManifest, String> {
    state
        .manifests
        .lock()
        .unwrap()
        .iter()
        .find(|m| m.id == id)
        .cloned()
        .ok_or_else(|| format!("Unknown provider: {id}"))
}

#[tauri::command]
fn get_provider_settings(
    state: State<'_, AppState>,
    id: String,
) -> Result<ProviderSettings, String> {
    let manifest = find_manifest(&state, &id)?;
    let (mut values, portable) = {
        let cfg = state.config.lock().unwrap();
        let values = settings::effective_values(&manifest, cfg.providers.get(&id));
        (values, cfg.portable_secrets)
    };
    let mut secret_error = None;
    for field in manifest.fields.iter().filter(|f| f.field_type == "secret") {
        match config::get_secret_for(&state.data_dir, portable, &id, &field.key) {
            Ok(Some(secret)) => {
                values.insert(field.key.clone(), secret.into());
            }
            Ok(None) => {}
            Err(err) => secret_error = Some(err),
        }
    }
    Ok(ProviderSettings {
        values,
        secret_error,
    })
}

/// `values` holds only the edited fields.
#[tauri::command]
fn save_provider_settings(
    state: State<'_, AppState>,
    id: String,
    values: Values,
) -> Result<(), String> {
    let manifest = find_manifest(&state, &id)?;
    let mut cfg = state.config.lock().unwrap();
    let mut next = cfg.clone();
    let saved = next.providers.entry(id.clone()).or_default();
    let secrets = settings::apply_values(&manifest, saved, &values)?;
    for (key, secret) in secrets {
        config::set_secret_for(&state.data_dir, next.portable_secrets, &id, &key, &secret)?;
    }
    config::save_config_to(&state.data_dir, &next)?;
    *cfg = next;
    Ok(())
}

#[tauri::command]
fn set_active_provider(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> Result<(), String> {
    find_manifest(&state, &id)?;
    {
        let mut cfg = state.config.lock().unwrap();
        let mut next = cfg.clone();
        next.active_provider = id;
        config::save_config_to(&state.data_dir, &next)?;
        *cfg = next;
    }
    publish_overlay_prefs(&app);
    Ok(())
}

#[tauri::command]
fn reload_providers(app: AppHandle) -> usize {
    reload_providers_inner(&app)
}

#[tauri::command]
fn open_settings(app: AppHandle) -> Result<(), String> {
    open_settings_window(&app)
}

/// The address is fixed here so that the page cannot open arbitrary links.
#[tauri::command]
fn open_provider_comparison() -> Result<(), String> {
    platform::open_in_default_app("https://soniox.com/compare/stt")
}

/// Sign-up addresses come from the provider files; only web pages are opened.
#[tauri::command]
fn open_provider_page(state: State<'_, AppState>, id: String) -> Result<(), String> {
    let url = find_manifest(&state, &id)?.signup_url.unwrap_or_default();
    if !url.starts_with("https://") || url.contains(char::is_whitespace) {
        return Err("This provider has no sign-up page".into());
    }
    platform::open_in_default_app(url)
}

const OVERLAY_CSS: &str = "overlay.css";
const OVERLAY_CSS_TEMPLATE: &str = include_str!("overlay-template.css");

/// The user's own styles for the overlay, applied after the built-in ones.
#[tauri::command]
fn get_overlay_css(state: State<'_, AppState>) -> String {
    std::fs::read_to_string(state.data_dir.join(OVERLAY_CSS)).unwrap_or_default()
}

/// Open `overlay.css`, creating it with examples first.
#[tauri::command]
fn edit_overlay_css(state: State<'_, AppState>) -> Result<(), String> {
    let path = state.data_dir.join(OVERLAY_CSS);
    if !path.exists() {
        std::fs::write(&path, OVERLAY_CSS_TEMPLATE).map_err(|e| e.to_string())?;
    }
    #[cfg(target_os = "windows")]
    return std::process::Command::new("notepad.exe")
        .arg(&path)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Could not open {OVERLAY_CSS}: {e}"));
    #[cfg(not(target_os = "windows"))]
    platform::open_in_default_app(&path)
}

#[tauri::command]
fn reload_overlay_css(app: AppHandle) {
    let _ = app.emit("overlay://css", ());
}

#[tauri::command]
async fn list_open_windows() -> Result<Vec<platform::AppWindow>, String> {
    tauri::async_runtime::spawn_blocking(platform::open_windows)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn get_launch_at_login(app: AppHandle) -> Result<bool, String> {
    use tauri_plugin_autostart::ManagerExt;
    app.autolaunch().is_enabled().map_err(|e| e.to_string())
}

#[tauri::command]
fn set_launch_at_login(app: AppHandle, enabled: bool) -> Result<(), String> {
    use tauri_plugin_autostart::ManagerExt;
    let result = if enabled {
        app.autolaunch().enable()
    } else {
        app.autolaunch().disable()
    };
    result.map_err(|e| e.to_string())
}

#[tauri::command]
fn open_folder(app: AppHandle, target: Option<String>) -> Result<(), String> {
    open_folder_target(&app, target.as_deref().unwrap_or("app"))
}

fn overlay_prefs(state: &AppState) -> OverlayPrefs {
    let cfg = state.config.lock().unwrap().clone();
    let provider_name = find_manifest(state, &cfg.active_provider)
        .map(|m| m.display_name)
        .unwrap_or_else(|_| cfg.active_provider.clone());
    OverlayPrefs {
        opacity: cfg.overlay_opacity.clamp(10, 100),
        show_level: cfg.overlay_level,
        show_timer: cfg.overlay_timer,
        font_size: cfg.overlay_font_size,
        accent: cfg.overlay_accent.clone(),
        text_color: cfg.overlay_text_color.clone(),
        background: cfg.overlay_background.clone(),
        compact: cfg.overlay_compact,
        profile: if cfg.profiles.len() > 1 {
            cfg.active_profile.clone()
        } else {
            String::new()
        },
        position: cfg.overlay_position.clone(),
        remember_geometry: cfg.overlay_remember_geometry,
        geometry: cfg.overlay_geometry.clone(),
        show_overlay: cfg.show_overlay,
        active_provider: cfg.active_provider.clone(),
        provider_name,
        hotkeys: cfg.hotkeys.clone(),
        data_dir: state.data_dir.to_string_lossy().into_owned(),
    }
}

/// Why the saved settings could not be used, if so.
#[tauri::command]
fn get_config_problem(state: State<'_, AppState>) -> Option<String> {
    state.config_problem.clone()
}

#[tauri::command]
fn get_overlay_prefs(state: State<'_, AppState>) -> OverlayPrefs {
    overlay_prefs(&state)
}

/// Keep the overlay's hotkey hints and provider name current. Takes the config lock.
pub(crate) fn publish_overlay_prefs(app: &AppHandle) {
    let _ = app.emit("overlay://prefs", overlay_prefs(&app.state::<AppState>()));
}

#[tauri::command]
fn save_overlay_geometry(app: AppHandle, state: State<'_, AppState>) -> Result<String, String> {
    let overlay = app
        .get_webview_window("overlay")
        .ok_or_else(|| "Overlay window not found".to_string())?;
    let pos = overlay.outer_position().map_err(|e| e.to_string())?;
    let size = overlay.outer_size().map_err(|e| e.to_string())?;
    let geom = platform::format_overlay_geometry(pos.x, pos.y, size.width, size.height);

    let cfg_snapshot = {
        let mut cfg = state.config.lock().unwrap();
        cfg.overlay_geometry = geom.clone();
        cfg.clone()
    };
    config::save_config_to(&state.data_dir, &cfg_snapshot)?;
    Ok(geom)
}

#[tauri::command]
fn reset_overlay_position(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    let overlay = app
        .get_webview_window("overlay")
        .ok_or_else(|| "Overlay window not found".to_string())?;
    let (compact, position) = {
        let cfg = state.config.lock().unwrap();
        (cfg.overlay_compact, cfg.overlay_position.clone())
    };
    platform::reset_overlay(&overlay, compact, &position)?;
    save_overlay_geometry(app, state).map(|_| ())
}

/// Show an opacity while the slider moves, without saving it. An auto-hidden overlay is shown
/// too; `set_overlay_opacity` hides it again.
#[tauri::command]
fn preview_overlay_opacity(app: AppHandle, opacity: u8) {
    let _ = app.emit("overlay://opacity", opacity.clamp(10, 100));
    apply_overlay_visibility(&app, true);
}

#[tauri::command]
fn set_overlay_opacity(
    app: AppHandle,
    state: State<'_, AppState>,
    opacity: u8,
) -> Result<u8, String> {
    let clamped = opacity.clamp(10, 100);
    let cfg_snapshot = {
        let mut cfg = state.config.lock().unwrap();
        cfg.overlay_opacity = clamped;
        cfg.clone()
    };
    config::save_config_to(&state.data_dir, &cfg_snapshot)?;
    let _ = app.emit("overlay://opacity", clamped);
    apply_overlay_visibility(&app, state.engine.is_active());
    Ok(clamped)
}

#[tauri::command]
fn show_overlay_menu(app: AppHandle) -> Result<(), String> {
    let overlay = app
        .get_webview_window("overlay")
        .ok_or_else(|| "Overlay window not found".to_string())?;
    let menu = build_app_menu(&app).map_err(|e| e.to_string())?;
    overlay.popup_menu(&menu).map_err(|e| e.to_string())
}

#[derive(Debug, Serialize)]
pub struct MicTestResult {
    pub peak: u8,
    /// The recording as base64 WAV. It is only kept in the Settings page, never on disk.
    pub wav: String,
}

// Audio calls block, so they run off the UI thread.
#[tauri::command]
async fn list_input_devices() -> Result<Vec<audio::DeviceInfo>, String> {
    tauri::async_runtime::spawn_blocking(audio::list_input_devices)
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn test_microphone(
    app: AppHandle,
    device_name: String,
    hostapi: String,
) -> Result<MicTestResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let test = audio::test_microphone(&device_name, &hostapi, |level| {
            let _ = app.emit("audio://level", level);
        })?;
        Ok(MicTestResult {
            peak: test.peak,
            wav: base64::engine::general_purpose::STANDARD.encode(test.wav),
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Saved settings plus stored secrets; `draft` holds unsaved edits from the Settings window.
fn provider_values(
    state: &AppState,
    manifest: &ProviderManifest,
    draft: &Values,
) -> Result<Values, String> {
    let (mut saved, portable) = {
        let cfg = state.config.lock().unwrap();
        let saved = cfg.providers.get(&manifest.id).cloned().unwrap_or_default();
        (saved, cfg.portable_secrets)
    };
    let edited_secrets = settings::apply_values(manifest, &mut saved, draft)?;
    let mut values = settings::effective_values(manifest, Some(&saved));
    for field in manifest.fields.iter().filter(|f| f.field_type == "secret") {
        let secret = match edited_secrets.iter().find(|(key, _)| *key == field.key) {
            Some((_, edited)) => Some(edited.trim().to_string()),
            None => config::get_secret_for(&state.data_dir, portable, &manifest.id, &field.key)?,
        };
        if let Some(secret) = secret {
            values.insert(field.key.clone(), secret.into());
        }
    }
    Ok(values)
}

fn vocabulary_terms(state: &AppState, manifest: &ProviderManifest) -> Vec<String> {
    if !manifest.vocabulary.supported {
        return Vec::new();
    }
    let active = state.config.lock().unwrap().active_vocabularies.clone();
    let dir = config::vocabularies_dir_in(&state.data_dir);
    vocab::load_merged_terms(&dir, &active, manifest.vocabulary.max_terms)
}

fn session_config(state: &AppState) -> Result<SessionConfig, String> {
    let (id, device_name, hostapi, limits, rules, commit_templates) = {
        let cfg = state.config.lock().unwrap();
        (
            cfg.active_provider.clone(),
            cfg.input_device.clone(),
            cfg.input_device_hostapi.clone(),
            Limits {
                without_text: (cfg.idle_stop_secs > 0)
                    .then(|| Duration::from_secs(cfg.idle_stop_secs.into())),
                total: (cfg.max_minutes > 0)
                    .then(|| Duration::from_secs(u64::from(cfg.max_minutes) * 60)),
            },
            replace::Rules::build(
                &vocab::active_replacements(&state.data_dir, &cfg.active_replacements),
                &cfg.template_words,
            )
            .0,
            match (cfg.template_auto_commit, cfg.template_commit_after_text) {
                (false, _) => CommitTemplates::Never,
                (true, false) => CommitTemplates::Alone,
                (true, true) => CommitTemplates::Last,
            },
        )
    };
    let manifest = find_manifest(state, &id)?;
    Ok(SessionConfig {
        values: provider_values(state, &manifest, &Values::new())?,
        terms: vocabulary_terms(state, &manifest),
        manifest,
        device_name,
        hostapi,
        limits,
        rules: Arc::new(rules),
        commit_templates,
    })
}

#[tauri::command]
async fn test_provider_connection(
    state: State<'_, AppState>,
    id: String,
    draft_values: Values,
) -> Result<(), String> {
    let manifest = find_manifest(&state, &id)?;
    let values = provider_values(&state, &manifest, &draft_values)?;
    let terms = vocabulary_terms(&state, &manifest);
    generic_ws::test_connection(ConnectionPlan::build(&manifest, &values, &terms)?).await
}

/// With auto-hide the overlay is only on screen while there is something to report.
fn apply_overlay_visibility(app: &AppHandle, active: bool) {
    let (visible, position) = {
        let state = app.state::<AppState>();
        let cfg = state.config.lock().unwrap();
        (
            cfg.show_overlay && (active || !cfg.overlay_auto_hide),
            cfg.overlay_position.clone(),
        )
    };
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(overlay) = handle.get_webview_window("overlay") {
            if visible {
                if let Err(err) = platform::bring_overlay_on_screen(&overlay, &position) {
                    tracing::warn!("Could not check the overlay position: {}", err);
                }
            }
            if let Err(err) = platform::set_overlay_visible(&overlay, visible) {
                tracing::warn!("Could not change overlay visibility: {}", err);
            }
        }
    });
}

fn publish_status(app: &AppHandle, status: StatusPayload) {
    let active = status.state != "idle";
    let _ = app.emit("dictation://status", status);
    apply_overlay_visibility(app, active);
    hotkeys::set_in_use(app, active);
}

fn start_dictation(app: &AppHandle) {
    let state = app.state::<AppState>();
    let started = session_config(&state).and_then(|cfg| state.engine.start(cfg));
    if let Err(err) = started {
        tracing::warn!("Could not start dictation: {}", err);
        state.engine.report(err, true);
    }
}

/// Whether to paste into `window`: the first matching rule, or else the general setting.
fn paste_into(rules: &[AppRule], window: Option<&platform::AppWindow>, default: bool) -> bool {
    let Some(window) = window else {
        return default;
    };
    let title = window.title.to_lowercase();
    rules
        .iter()
        .find(|rule| {
            let (app, part) = (rule.app.trim(), rule.title.trim());
            (app.is_empty() || app.to_lowercase() == window.app.to_lowercase())
                && title.contains(&part.to_lowercase())
        })
        .map_or(default, |rule| !rule.type_text)
}

fn cue(app: &AppHandle, cue: Cue) {
    if app.state::<AppState>().config.lock().unwrap().sounds {
        sound::play(cue);
    }
}

/// Put `text` into the focused application. If that fails the overlay holds it.
async fn insert_text(app: &AppHandle, text: String) {
    let state = app.state::<AppState>();
    let options = {
        let cfg = state.config.lock().unwrap();
        inject::Options {
            use_clipboard: paste_into(
                &cfg.app_rules,
                platform::focused_window().as_ref(),
                cfg.use_clipboard,
            ),
            restore_clipboard: cfg.restore_clipboard,
            append_space: cfg.append_space,
            delay: Duration::from_millis(cfg.paste_delay_ms.into()),
            restore_delay: Duration::from_millis(cfg.restore_delay_ms.into()),
        }
    };
    let to_inject = text.clone();
    let injected = tauri::async_runtime::spawn_blocking(move || inject::inject(&to_inject, options))
        .await
        .map_err(|e| e.to_string())
        .and_then(|result| result);
    match injected {
        Ok(()) => {
            state.history.relabel(&text, EntryStatus::Inserted);
            cue(app, Cue::Inserted);
        }
        Err(err) => {
            tracing::warn!("Could not insert text: {}", err);
            state.history.relabel(&text, EntryStatus::NotInserted);
            state.engine.hold(text, err);
        }
    }
}

/// Insert held text, or finalize the running dictation and insert that.
async fn commit_dictation(app: &AppHandle) {
    let state = app.state::<AppState>();
    let wait = state.config.lock().unwrap().wait_for_final;
    let text = match state.engine.take_held() {
        Some(held) => Some(held),
        None => state.engine.commit(wait).await,
    };
    if let Some(text) = text {
        insert_text(app, text).await;
    }
}

/// Insert a template that was said on its own, unless that session has ended meanwhile.
async fn commit_template(app: &AppHandle, session: u64) {
    let state = app.state::<AppState>();
    if state.engine.generation() == session && state.engine.state() == SessionState::Recording {
        commit_dictation(app).await;
    }
}

fn discard(app: &AppHandle) {
    let state = app.state::<AppState>();
    if state.engine.is_active() {
        cue(app, Cue::Discarded);
    }
    state.engine.discard();
}

/// Insert the last dictation once more, for when it ended up in the wrong place.
async fn reinsert_last(app: &AppHandle) {
    let state = app.state::<AppState>();
    if state.engine.state() != SessionState::Idle {
        return;
    }
    if let Some(text) = state.engine.take_held().or_else(|| state.history.last()) {
        insert_text(app, text).await;
    }
}

/// Hide Settings and insert into the application underneath.
#[tauri::command]
async fn insert_from_history(app: AppHandle, text: String) -> Result<(), String> {
    let state = app.state::<AppState>();
    if state.engine.state() != SessionState::Idle {
        return Err("Finish the current dictation first".into());
    }
    if let Some(settings) = app.get_webview_window("settings") {
        settings.hide().map_err(|e| e.to_string())?;
    }
    for _ in 0..20 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        if platform::other_app_focused() {
            insert_text(&app, text).await;
            return Ok(());
        }
    }
    let message = "No other window is in focus. Click where the text should go, then insert";
    state.engine.hold(text, message.into());
    Ok(())
}

async fn toggle(app: &AppHandle) {
    if app.state::<AppState>().engine.state() == SessionState::Idle {
        start_dictation(app);
    } else {
        commit_dictation(app).await;
    }
}

/// Commit waits on the provider, so it runs in its own task and Discard stays responsive.
fn run_hotkey(app: &AppHandle, action: hotkeys::Action) {
    use hotkeys::Action;
    match action {
        Action::Toggle | Action::Commit => {
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                if action == Action::Toggle {
                    toggle(&app).await;
                } else {
                    commit_dictation(&app).await;
                }
            });
        }
        Action::HoldStart => {
            let state = app.state::<AppState>();
            if state.engine.state() == SessionState::Idle {
                start_dictation(app);
                let started = state.engine.state() != SessionState::Idle;
                state.holding.store(started, Ordering::SeqCst);
            }
        }
        Action::HoldEnd => {
            if app.state::<AppState>().holding.swap(false, Ordering::SeqCst) {
                let app = app.clone();
                tauri::async_runtime::spawn(async move {
                    // Already ended by an error or a limit: held text waits for the user.
                    if app.state::<AppState>().engine.state() != SessionState::Idle {
                        commit_dictation(&app).await;
                    }
                });
            }
        }
        Action::NextProfile => {
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                let switched = profiles::switch_to_next(&app);
                let message = switched.map_or_else(|err| err, |name| format!("Profile: {name}"));
                app.state::<AppState>().engine.notice(message).await;
            });
        }
        Action::Discard => discard(app),
        Action::Settings | Action::History => {
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || {
                let opened = if action == Action::History {
                    open_history(&handle)
                } else {
                    open_settings_window(&handle)
                };
                if let Err(err) = opened {
                    tracing::warn!("Failed to open settings window: {}", err);
                }
            });
        }
        Action::Reinsert => {
            let app = app.clone();
            tauri::async_runtime::spawn(async move { reinsert_last(&app).await });
        }
        Action::Quit => app.exit(0),
    }
}

#[tauri::command]
fn get_hotkey_errors(app: AppHandle) -> Vec<String> {
    hotkeys::errors(&app)
}

/// Advice for desktops where the registered shortcuts cannot work everywhere.
#[tauri::command]
fn get_hotkey_note() -> Option<&'static str> {
    #[cfg(target_os = "linux")]
    if platform::is_wayland() {
        return Some(
            "Wayland does not deliver these keys while another application is focused. In your \
             desktop's keyboard settings, bind keys to: carbonstt --toggle, --commit, --discard, --reinsert.",
        );
    }
    #[cfg(target_os = "macos")]
    return Some(
        "On Mac keyboards hold Fn for F-keys, or turn on \"Use F1, F2, etc. keys as standard \
         function keys\" in System Settings > Keyboard.",
    );
    #[allow(unreachable_code)]
    None
}

/// From the menu: put the last dictation on the clipboard.
async fn copy_last_dictation(app: &AppHandle) {
    let state = app.state::<AppState>();
    let Some(text) = state.history.last_or_saved() else {
        return state.engine.notice("There is no dictation to copy yet".into()).await;
    };
    match copy_text(text).await {
        Ok(()) => state.engine.notice("Last dictation copied".into()).await,
        Err(err) => state.engine.report(format!("Could not copy: {err}"), false),
    }
}

#[tauri::command]
async fn copy_text(text: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || inject::copy(&text))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
fn suspend_hotkeys(app: AppHandle) {
    hotkeys::suspend(&app);
}

#[tauri::command]
fn resume_hotkeys(app: AppHandle, state: State<'_, AppState>) {
    let bindings = state.config.lock().unwrap().hotkeys.clone();
    hotkeys::resume(&app, &bindings);
}

/// Returns the shortcuts that could not be registered; an invalid set is not saved.
#[tauri::command]
fn set_hotkeys(
    app: AppHandle,
    state: State<'_, AppState>,
    bindings: HotkeyConfig,
) -> Result<Vec<String>, String> {
    hotkeys::parse(&bindings)?;
    {
        let mut cfg = state.config.lock().unwrap();
        let mut next = cfg.clone();
        next.hotkeys = bindings.clone();
        config::save_config_to(&state.data_dir, &next)?;
        *cfg = next;
    }
    publish_overlay_prefs(&app);
    Ok(hotkeys::register(&app, &bindings))
}

const BEHAVIOUR_KEYS: [&str; 35] = [
    "active_vocabularies",
    "input_device",
    "input_device_hostapi",
    "use_clipboard",
    "restore_clipboard",
    "append_space",
    "wait_for_final",
    "portable_secrets",
    "show_overlay",
    "overlay_position",
    "overlay_remember_geometry",
    "overlay_auto_hide",
    "overlay_level",
    "overlay_timer",
    "debug_logging",
    "history_mode",
    "paste_delay_ms",
    "restore_delay_ms",
    "idle_stop_secs",
    "max_minutes",
    "active_replacements",
    "template_words",
    "template_auto_commit",
    "template_commit_after_text",
    "app_rules",
    "sounds",
    "tray_status",
    "overlay_font_size",
    "overlay_accent",
    "overlay_text_color",
    "overlay_background",
    "overlay_compact",
    "statistics",
    "typing_wpm",
    "setup_done",
];

fn patch_config(current: &AppConfig, patch: Values) -> Result<AppConfig, String> {
    let mut value = serde_json::to_value(current).map_err(|e| e.to_string())?;
    let fields = value.as_object_mut().ok_or("Invalid configuration")?;
    for (key, new) in patch {
        if !BEHAVIOUR_KEYS.contains(&key.as_str()) {
            return Err(format!("Unknown setting: {key}"));
        }
        fields.insert(key, new);
    }
    let mut next: AppConfig =
        serde_json::from_value(value).map_err(|e| format!("Invalid setting: {e}"))?;
    next.clamp();
    Ok(next)
}

/// Change individual Behaviour settings, leaving the rest of the config as it is.
#[tauri::command]
fn update_behaviour(
    app: AppHandle,
    state: State<'_, AppState>,
    patch: Values,
) -> Result<AppConfig, String> {
    let (previous, next) = {
        let mut cfg = state.config.lock().unwrap();
        let previous = cfg.clone();
        let next = patch_config(&previous, patch)?;
        if next.portable_secrets != previous.portable_secrets {
            let keys: Vec<(String, String)> = state
                .manifests
                .lock()
                .unwrap()
                .iter()
                .flat_map(|m| {
                    m.fields
                        .iter()
                        .filter(|f| f.field_type == "secret")
                        .map(|f| (m.id.clone(), f.key.clone()))
                })
                .collect();
            config::migrate_secrets(&state.data_dir, next.portable_secrets, &keys)?;
        }
        state.history.set_mode(next.history_mode)?;
        if let Err(err) = config::save_config_to(&state.data_dir, &next) {
            let _ = state.history.set_mode(previous.history_mode);
            return Err(err);
        }
        *cfg = next.clone();
        (previous, next)
    };
    logging::set_debug(next.debug_logging);
    if next.overlay_position != previous.overlay_position {
        if let Some(overlay) = app.get_webview_window("overlay") {
            platform::position_overlay_default(&overlay, &next.overlay_position)?;
        }
    }
    if next.overlay_compact != previous.overlay_compact {
        if let Some(overlay) = app.get_webview_window("overlay") {
            platform::apply_overlay_layout(&overlay, next.overlay_compact)?;
        }
    }
    if next.tray_status != previous.tray_status {
        tray::refresh(&app);
    }
    publish_overlay_prefs(&app);
    apply_overlay_visibility(&app, state.engine.is_active());
    Ok(next)
}

#[tauri::command]
async fn toggle_dictation(app: AppHandle) {
    toggle(&app).await;
}

#[tauri::command]
async fn commit_and_stop(app: AppHandle) {
    commit_dictation(&app).await;
}

#[tauri::command]
fn cancel_dictation(app: AppHandle) {
    discard(&app);
}

fn started_message(hotkeys: &HotkeyConfig) -> String {
    let settings = "Click the tray icon for Settings.";
    if hotkeys.toggle.is_empty() {
        return settings.into();
    }
    let keys = hotkeys.toggle.replace("Key", "").replace("Digit", "");
    format!("Press {keys} to dictate. {settings}")
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(target_os = "linux")]
    platform::prefer_x11_windows();

    // Portable-first: resolve root folder next to the executable (or repo root in dev).
    let data_dir = config::app_data_dir();
    let (cfg, config_problem) = config::load_config_from(&data_dir);
    logging::init(&data_dir, cfg.debug_logging);
    if let Some(problem) = &config_problem {
        tracing::warn!("{problem}");
    }

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            let action = hotkeys::Action::from_args(&args).unwrap_or(hotkeys::Action::Settings);
            run_hotkey(app, action);
        }))
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        .on_menu_event(|app, event| {
            handle_menu_event(app, event.id().as_ref());
        })
        .on_window_event(|window, event| {
            // Never leave hotkeys released if Settings goes away mid-capture.
            if window.label() == "settings"
                && matches!(
                    event,
                    WindowEvent::Focused(false) | WindowEvent::CloseRequested { .. }
                )
            {
                let app = window.app_handle();
                if let Some(state) = app.try_state::<AppState>() {
                    let bindings = state.config.lock().unwrap().hotkeys.clone();
                    hotkeys::resume(app, &bindings);
                }
            }
            // Closing Settings hides it so the tray app keeps running.
            if window.label() == "settings" {
                if let WindowEvent::CloseRequested { api, .. } = event {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .setup(move |app| {
            // Menu bar utility: no Dock icon, and it does not come forward on its own.
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);

            match app.path().resource_dir() {
                Ok(resources) => config::seed_defaults(&resources, &data_dir),
                Err(err) => tracing::warn!("No resource folder: {}", err),
            }
            let providers_dir = config::providers_dir_in(&data_dir);
            let _vocab_dir = config::vocabularies_dir_in(&data_dir);
            let _replacements_dir = config::replacements_dir_in(&data_dir);

            let manifests = load_manifests(&[providers_dir.as_path()]);

            tracing::info!(
                "carbonstt data dir: {:?} ({} provider manifests)",
                data_dir,
                manifests.len()
            );

            let show_overlay = cfg.show_overlay && !cfg.overlay_auto_hide;
            let first_run = !cfg.setup_done;
            let compact = cfg.overlay_compact;
            let bindings = cfg.hotkeys.clone();
            let remember_geometry = cfg.overlay_remember_geometry;
            let saved_geometry = cfg.overlay_geometry.clone();
            let default_position = cfg.overlay_position.clone();

            let emitter = app.handle().clone();
            let history = Arc::new(History::new(data_dir.clone(), cfg.history_mode));
            let last_state = Mutex::new("idle");
            let sink = Arc::new(move |event| {
                let _ = match event {
                    UiEvent::Text(text) => emitter.emit("dictation://text", text),
                    UiEvent::Status(status) => {
                        let before = std::mem::replace(&mut *last_state.lock().unwrap(), status.state);
                        if before != status.state {
                            match status.state {
                                "recording" => cue(&emitter, Cue::Ready),
                                "error" | "held" => cue(&emitter, Cue::Problem),
                                // A dictation that stopped by itself, not a short message.
                                "notice" if before != "idle" => cue(&emitter, Cue::Problem),
                                _ => {}
                            }
                            tray::show(&emitter, TrayStatus::from_state(status.state));
                        }
                        publish_status(&emitter, status);
                        Ok(())
                    }
                    UiEvent::Level(level) => emitter.emit("dictation://level", level),
                    UiEvent::StoppingIn(secs) => emitter.emit("dictation://stopping", secs),
                    UiEvent::Connected(connected) => {
                        if connected {
                            tray::show(&emitter, TrayStatus::Recording);
                        } else {
                            cue(&emitter, Cue::Problem);
                            tray::show(&emitter, TrayStatus::Problem);
                        }
                        emitter.emit("dictation://connected", connected)
                    }
                    UiEvent::TemplateReady(session) => {
                        let app = emitter.clone();
                        tauri::async_runtime::spawn(async move { commit_template(&app, session).await });
                        Ok(())
                    }
                    UiEvent::Committed {
                        provider,
                        words,
                        seconds,
                    } => {
                        let state = emitter.state::<AppState>();
                        if state.config.lock().unwrap().statistics {
                            let month = chrono::Local::now().format("%Y-%m").to_string();
                            if let Err(err) = state.stats.add(&month, &provider, words, seconds) {
                                tracing::warn!("Could not save statistics: {err}");
                            }
                        }
                        Ok(())
                    }
                };
            });
            let engine = DictationEngine::new(sink, history.clone());

            app.manage(AppState {
                engine,
                history,
                stats: Stats::new(&data_dir),
                holding: AtomicBool::new(false),
                tray_status: Mutex::default(),
                data_dir,
                config_problem,
                config: Mutex::new(cfg),
                manifests: Mutex::new(manifests),
            });

            // Only now: the pages ask for `AppState` as soon as they load.
            for window in &app.config().app.windows {
                tauri::WebviewWindowBuilder::from_config(app.handle(), window)?.build()?;
            }

            hotkeys::init(app.handle(), run_hotkey);
            hotkeys::register(app.handle(), &bindings);

            // Build system tray icon and menu.
            let tray_menu = build_app_menu(app.handle())?;
            let mut tray_builder = TrayIconBuilder::with_id(TRAY_ID)
                .tooltip("carbonstt")
                .menu(&tray_menu)
                .show_menu_on_left_click(false)
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        let _ = open_settings_window(tray.app_handle());
                    }
                });

            if let Some(icon) = app.default_window_icon() {
                tray_builder = tray_builder.icon(icon.clone());
            }
            let tray = tray_builder.build(app)?;
            if first_run {
                open_settings_window(app.handle())?;
            } else if !show_overlay {
                // Nothing else on screen shows that the app has started.
                if let Err(err) = platform::notify_started(&tray, &started_message(&bindings)) {
                    tracing::warn!("Could not show the start notification: {}", err);
                }
            }

            // Configure overlay: non-activating window flags + restore/active-monitor position.
            if let Some(overlay) = app.get_webview_window("overlay") {
                if let Err(err) = platform::make_overlay_non_activating(&overlay) {
                    tracing::warn!("Could not set non-activating overlay flags: {}", err);
                }
                if compact {
                    if let Err(err) = platform::apply_overlay_layout(&overlay, true) {
                        tracing::warn!("Could not set the compact overlay: {}", err);
                    }
                }
                if let Err(err) = platform::restore_or_position_overlay(
                    &overlay,
                    remember_geometry,
                    &saved_geometry,
                    &default_position,
                ) {
                    tracing::warn!("Could not position overlay window: {}", err);
                }
                // GTK reports a placeholder size until the window is mapped, so place it again.
                #[cfg(target_os = "linux")]
                {
                    let handle = app.handle().clone();
                    tauri::async_runtime::spawn(async move {
                        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
                        let _ = handle.clone().run_on_main_thread(move || {
                            if let Some(overlay) = handle.get_webview_window("overlay") {
                                let _ = platform::restore_or_position_overlay(
                                    &overlay,
                                    remember_geometry,
                                    &saved_geometry,
                                    &default_position,
                                );
                            }
                        });
                    });
                }
                if !show_overlay {
                    let _ = overlay.hide();
                }
            }

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            list_providers,
            reload_providers,
            get_provider_settings,
            save_provider_settings,
            set_active_provider,
            list_input_devices,
            test_microphone,
            test_provider_connection,
            open_settings,
            open_folder,
            open_provider_comparison,
            open_provider_page,
            get_overlay_css,
            edit_overlay_css,
            reload_overlay_css,
            list_open_windows,
            get_launch_at_login,
            set_launch_at_login,
            profiles::get_profiles_overview,
            profiles::set_languages,
            profiles::create_profile,
            profiles::switch_profile,
            profiles::delete_profile,
            profiles::choose_provider,
            stats::get_statistics,
            stats::clear_statistics,
            vocab::add_vocab_term,
            vocab::add_correction,
            vocab::check_replacements,
            get_overlay_prefs,
            get_config_problem,
            save_overlay_geometry,
            reset_overlay_position,
            set_overlay_opacity,
            preview_overlay_opacity,
            show_overlay_menu,
            config::get_config,
            history::get_history,
            history::clear_history,
            insert_from_history,
            vocab::list_vocab_files,
            vocab::read_vocab_file,
            vocab::save_vocab_file,
            vocab::create_vocab_file,
            vocab::delete_vocab_file,
            vocab::import_vocab_file,
            vocab::export_vocab_file,
            vocab::open_vocab_file,
            toggle_dictation,
            commit_and_stop,
            cancel_dictation,
            get_hotkey_errors,
            get_hotkey_note,
            copy_text,
            suspend_hotkeys,
            resume_hotkeys,
            set_hotkeys,
            update_behaviour
        ])
        .build(tauri::generate_context!())
        .expect("error while running carbonstt")
        .run(|app, event| {
            if let RunEvent::Exit = event {
                if let Some(state) = app.try_state::<AppState>() {
                    // Saves a running dictation, which the history mode may then clear.
                    state.engine.stop();
                    state.history.clear_for_exit();
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use history::HistoryMode;
    use serde_json::json;

    #[test]
    fn behaviour_patch_is_validated_and_clamped() {
        let patch = |v| patch_config(&AppConfig::default(), serde_json::from_value(v).unwrap());
        let next = patch(json!({
            "history_mode": "off", "restore_delay_ms": 1, "idle_stop_secs": 3, "max_minutes": 0
        }))
        .unwrap();
        assert_eq!(next.history_mode, HistoryMode::Off);
        assert_eq!((next.restore_delay_ms, next.idle_stop_secs, next.max_minutes), (50, 15, 0));
        assert!(patch(json!({"history_mode": "sometimes"})).is_err());
        assert!(patch(json!({"active_provider": "x"})).is_err());
    }

    #[test]
    fn window_rules_override_the_general_setting() {
        let window = |app: &str, title: &str| platform::AppWindow {
            app: app.into(),
            title: title.into(),
        };
        let rule = |app: &str, title: &str, type_text| AppRule {
            app: app.into(),
            title: title.into(),
            type_text,
        };
        let rules = [
            rule("mstsc.exe", "paste here", false),
            rule("MSTSC.exe", "", true),
            rule("", "citrix", true),
        ];
        let paste = |w: platform::AppWindow| paste_into(&rules, Some(&w), true);
        assert!(!paste(window("mstsc.exe", "server")));
        assert!(paste(window("mstsc.exe", "Paste Here - server")));
        assert!(!paste(window("chrome.exe", "RIS - Citrix Workspace")));
        assert!(paste(window("notepad.exe", "a")));
        assert!(!paste_into(&rules, None, false));
    }

    #[test]
    fn start_message_names_the_hotkey() {
        let mut keys = HotkeyConfig::default();
        assert!(started_message(&keys).starts_with("Press F9 to dictate."));
        keys.toggle = "Ctrl+Alt+KeyD".into();
        assert!(started_message(&keys).starts_with("Press Ctrl+Alt+D to dictate."));
        keys.toggle.clear();
        assert_eq!(started_message(&keys), "Click the tray icon for Settings.");
    }

    #[test]
    fn older_config_gets_safe_defaults() {
        let cfg: AppConfig = serde_json::from_str(r#"{"active_provider": "omi"}"#).unwrap();
        assert_eq!(cfg.history_mode, HistoryMode::Keep);
        assert_eq!((cfg.idle_stop_secs, cfg.max_minutes), (120, 15));
        assert_eq!(cfg.hotkeys.reinsert, "Ctrl+F9");
        assert!(cfg.active_replacements.len() == 2 && cfg.overlay_auto_hide);
        assert_eq!(cfg.overlay_accent, "#F0A468");
    }
}
