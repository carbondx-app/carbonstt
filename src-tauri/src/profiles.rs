//! Languages, how well each provider supports them, and profiles.
//! A profile is a named set of provider, language, vocabularies and replacement files. The
//! active one follows whatever is changed in Settings; switching stores it and applies another.

use crate::config::{self, AppConfig, Profile};
use crate::provider::settings::effective_values;
use crate::provider::{FieldSpec, ProviderManifest};
use crate::session::SessionState;
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;
use tauri::{AppHandle, Emitter, Manager, State};

/// `lt-LT` and `LT` are both `lt`; codes that differ between providers become one.
pub fn neutral_code(code: &str) -> String {
    let base = code.trim().to_lowercase();
    let base = base.split(['-', '_']).next().unwrap_or_default();
    match base {
        "nb" => "no",
        "cmn" => "zh",
        "tl" => "fil",
        other => other,
    }
    .to_string()
}

fn valid_code(code: &str) -> bool {
    (2..=3).contains(&code.len()) && code.chars().all(|c| c.is_ascii_lowercase())
}

fn clean_languages(languages: &[String]) -> Result<Vec<String>, String> {
    let mut clean: Vec<String> = Vec::new();
    for raw in languages {
        let code = neutral_code(raw);
        if !valid_code(&code) {
            return Err(format!("\"{raw}\" is not a language code such as lt or en"));
        }
        if !clean.contains(&code) {
            clean.push(code);
        }
    }
    Ok(clean)
}

fn language_field(manifest: &ProviderManifest) -> Option<&FieldSpec> {
    manifest
        .fields
        .iter()
        .find(|f| matches!(f.key.as_str(), "languages" | "language" | "language_code"))
}

fn option_values(field: &FieldSpec) -> Vec<String> {
    let value = |o: &toml::Value| match o {
        toml::Value::String(s) => Some(s.clone()),
        other => other.get("value")?.as_str().map(str::to_string),
    };
    field.options.iter().flatten().filter_map(value).collect()
}

fn model(manifest: &ProviderManifest, cfg: &AppConfig) -> Option<String> {
    let values = effective_values(manifest, cfg.providers.get(&manifest.id));
    ["model", "model_id", "speech_model"]
        .iter()
        .find_map(|key| values.get(*key)?.as_str().map(str::to_string))
}

/// "strong" | "supported" | "limited" | "unconfirmed" | "unsupported"
fn support_level(manifest: &ProviderManifest, model: Option<&str>, language: &str) -> &'static str {
    let spec = &manifest.languages;
    let has = |list: &[String]| list.iter().any(|c| neutral_code(c) == language);
    if let Some(list) = model.and_then(|m| spec.models.get(m)) {
        return if has(list) { "supported" } else { "unsupported" };
    }
    if has(&spec.strong) {
        return "strong";
    }
    if has(&spec.limited) {
        return "limited";
    }
    let listed = match &spec.supported {
        Some(list) => has(list),
        None => language_field(manifest).is_some_and(|f| has(&option_values(f))),
    };
    match (listed, spec.complete) {
        (true, _) => "supported",
        (false, true) => "unsupported",
        (false, false) => "unconfirmed",
    }
}

/// The provider's own setting for `languages`, most important first. `None` if it has no
/// language setting or knows none of them.
fn language_value(manifest: &ProviderManifest, languages: &[String]) -> Option<(String, Value)> {
    let field = language_field(manifest)?;
    let options = option_values(field);
    let codes: Vec<String> = languages
        .iter()
        .filter_map(|code| {
            let listed = options.iter().find(|o| neutral_code(o) == *code).cloned();
            listed.or_else(|| (!manifest.languages.complete).then(|| code.clone()))
        })
        .collect();
    let first = codes.first()?.clone();
    let value = if field.field_type == "multi_select" {
        codes.into()
    } else {
        first.into()
    };
    Some((field.key.clone(), value))
}

fn set_provider_languages(cfg: &mut AppConfig, manifest: &ProviderManifest, languages: &[String]) {
    if let Some((key, value)) = language_value(manifest, languages) {
        cfg.providers
            .entry(manifest.id.clone())
            .or_default()
            .insert(key, value);
    }
}

fn find<'a>(manifests: &'a [ProviderManifest], id: &str) -> Option<&'a ProviderManifest> {
    manifests.iter().find(|m| m.id == id)
}

fn capture(cfg: &AppConfig, manifests: &[ProviderManifest], name: &str) -> Profile {
    let language = find(manifests, &cfg.active_provider).and_then(|m| {
        let key = &language_field(m)?.key;
        effective_values(m, cfg.providers.get(&m.id)).remove(key)
    });
    Profile {
        name: name.into(),
        provider: cfg.active_provider.clone(),
        language,
        vocabularies: cfg.active_vocabularies.clone(),
        replacements: cfg.active_replacements.clone(),
    }
}

/// Bring the stored copy of the active profile up to date with the settings.
fn sync_active(cfg: &mut AppConfig, manifests: &[ProviderManifest]) {
    let current = capture(cfg, manifests, &cfg.active_profile);
    if let Some(active) = cfg.profiles.iter_mut().find(|p| p.name == current.name) {
        *active = current;
    }
}

fn apply(cfg: &mut AppConfig, manifests: &[ProviderManifest], name: &str) -> Result<(), String> {
    let profile = cfg
        .profiles
        .iter()
        .find(|p| p.name == name)
        .cloned()
        .ok_or_else(|| format!("Unknown profile: {name}"))?;
    let manifest = find(manifests, &profile.provider)
        .ok_or_else(|| format!("{name} uses a missing provider: {}", profile.provider))?;
    if let (Some(field), Some(language)) = (language_field(manifest), profile.language) {
        cfg.providers
            .entry(manifest.id.clone())
            .or_default()
            .insert(field.key.clone(), language);
    }
    cfg.active_provider = profile.provider;
    cfg.active_vocabularies = profile.vocabularies;
    cfg.active_replacements = profile.replacements;
    cfg.active_profile = profile.name;
    Ok(())
}

fn check_name(cfg: &AppConfig, name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 30 {
        return Err("Enter a name of up to 30 characters".into());
    }
    if cfg.profiles.iter().any(|p| p.name.to_lowercase() == name.to_lowercase()) {
        return Err(format!("There is already a profile named {name}"));
    }
    Ok(name.into())
}

fn create(
    cfg: &mut AppConfig,
    manifests: &[ProviderManifest],
    name: &str,
    provider: &str,
    languages: &[String],
) -> Result<(), String> {
    let manifest = find(manifests, provider).ok_or("Choose a provider")?;
    if cfg.profiles.is_empty() {
        // What was set up before profiles stays available.
        if name.trim().eq_ignore_ascii_case("Default") {
            return Err("\"Default\" is used for your current settings. Choose another name".into());
        }
        cfg.profiles.push(capture(cfg, manifests, "Default"));
        cfg.active_profile = "Default".into();
    }
    let name = check_name(cfg, name)?;
    sync_active(cfg, manifests);
    cfg.active_provider = provider.into();
    set_provider_languages(cfg, manifest, languages);
    cfg.profiles.push(capture(cfg, manifests, &name));
    cfg.active_profile = name;
    Ok(())
}

fn remove(cfg: &mut AppConfig, manifests: &[ProviderManifest], name: &str) -> Result<(), String> {
    sync_active(cfg, manifests);
    let next = cfg.profiles.iter().find(|p| p.name != name).map(|p| p.name.clone());
    if cfg.active_profile == name {
        match next {
            Some(next) => apply(cfg, manifests, &next)?,
            None => cfg.active_profile.clear(),
        }
    }
    cfg.profiles.retain(|p| p.name != name);
    Ok(())
}

/// Change the profiles while no dictation runs, save, and tell every window.
fn change(
    app: &AppHandle,
    action: impl FnOnce(&mut AppConfig, &[ProviderManifest]) -> Result<(), String>,
) -> Result<(), String> {
    let state = app.state::<crate::AppState>();
    if state.engine.state() != SessionState::Idle {
        return Err("Finish the current dictation first".into());
    }
    {
        // Same lock order as everywhere else: config, then manifests.
        let mut cfg = state.config.lock().unwrap();
        let manifests = state.manifests.lock().unwrap();
        let mut next = cfg.clone();
        action(&mut next, &manifests)?;
        config::save_config_to(&state.data_dir, &next)?;
        *cfg = next;
    }
    crate::publish_overlay_prefs(app);
    crate::refresh_tray_menu(app);
    let _ = app.emit("config://changed", ());
    Ok(())
}

pub fn switch(app: &AppHandle, name: &str) -> Result<(), String> {
    change(app, |cfg, manifests| {
        sync_active(cfg, manifests);
        apply(cfg, manifests, name)
    })
}

/// Switch to the next profile in the list. Returns its name.
pub fn switch_to_next(app: &AppHandle) -> Result<String, String> {
    let next = {
        let state = app.state::<crate::AppState>();
        let cfg = state.config.lock().unwrap();
        let active = cfg.profiles.iter().position(|p| p.name == cfg.active_profile);
        let index = active.map_or(0, |i| (i + 1) % cfg.profiles.len().max(1));
        cfg.profiles.get(index).map(|p| p.name.clone())
    }
    .ok_or("No profiles yet. Add them in Settings > Profiles")?;
    switch(app, &next)?;
    Ok(next)
}

#[derive(Debug, Serialize)]
pub struct ProviderLanguages {
    id: String,
    name: String,
    active: bool,
    levels: BTreeMap<String, &'static str>,
    /// Takes several languages at once.
    several: bool,
    note: Option<String>,
    source: Option<String>,
    checked: Option<String>,
    free_trial: Option<String>,
    has_signup_page: bool,
    suggest_order: Option<u32>,
    highlight: Option<String>,
    suggest_for: Option<Vec<String>>,
}

#[derive(Debug, Serialize)]
pub struct Overview {
    languages: Vec<String>,
    /// Codes some provider offers, for suggestions.
    known: Vec<String>,
    providers: Vec<ProviderLanguages>,
    profiles: Vec<Profile>,
    active_profile: String,
}

#[tauri::command]
pub fn get_profiles_overview(state: State<'_, crate::AppState>) -> Overview {
    let mut cfg = state.config.lock().unwrap().clone();
    let manifests = state.manifests.lock().unwrap();
    sync_active(&mut cfg, &manifests);
    let mut known: Vec<String> = manifests
        .iter()
        .filter_map(language_field)
        .flat_map(option_values)
        .map(|c| neutral_code(&c))
        .filter(|c| valid_code(c))
        .collect();
    known.sort();
    known.dedup();
    let providers = manifests
        .iter()
        .map(|m| {
            let model = model(m, &cfg);
            let level = |code: &String| support_level(m, model.as_deref(), code);
            ProviderLanguages {
                id: m.id.clone(),
                name: m.display_name.clone(),
                active: m.id == cfg.active_provider,
                levels: known.iter().chain(&cfg.languages).map(|c| (c.clone(), level(c))).collect(),
                several: language_field(m).is_some_and(|f| f.field_type == "multi_select"),
                note: m.languages.note.clone(),
                source: m.languages.source.clone(),
                checked: m.languages.checked.clone(),
                free_trial: m.free_trial.clone(),
                has_signup_page: m.signup_url.is_some(),
                suggest_order: m.suggest_order,
                highlight: m.highlight.clone(),
                suggest_for: m.suggest_for.clone(),
            }
        })
        .collect();
    Overview {
        languages: cfg.languages,
        known,
        providers,
        profiles: cfg.profiles,
        active_profile: cfg.active_profile,
    }
}

/// Keeps the priority order. Provider settings do not change until a profile uses them.
#[tauri::command]
pub fn set_languages(state: State<'_, crate::AppState>, languages: Vec<String>) -> Result<(), String> {
    let languages = clean_languages(&languages)?;
    let mut cfg = state.config.lock().unwrap();
    let mut next = cfg.clone();
    next.languages = languages;
    config::save_config_to(&state.data_dir, &next)?;
    *cfg = next;
    Ok(())
}

#[tauri::command]
pub fn create_profile(
    app: AppHandle,
    name: String,
    provider: String,
    languages: Vec<String>,
) -> Result<(), String> {
    let languages = clean_languages(&languages)?;
    change(&app, |cfg, manifests| {
        create(cfg, manifests, &name, &provider, &languages)
    })
}

#[tauri::command]
pub fn switch_profile(app: AppHandle, name: String) -> Result<(), String> {
    switch(&app, &name)
}

#[tauri::command]
pub fn delete_profile(app: AppHandle, name: String) -> Result<(), String> {
    change(&app, |cfg, manifests| remove(cfg, manifests, &name))
}

/// First-launch setup: remember the languages and use them with this provider.
#[tauri::command]
pub fn choose_provider(app: AppHandle, provider: String, languages: Vec<String>) -> Result<(), String> {
    let languages = clean_languages(&languages)?;
    change(&app, |cfg, manifests| {
        let manifest = find(manifests, &provider).ok_or("Choose a provider")?;
        cfg.active_provider = provider.clone();
        set_provider_languages(cfg, manifest, &languages);
        if !languages.is_empty() {
            cfg.languages = languages;
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::load_manifests;
    use serde_json::json;
    use std::path::Path;

    fn manifests() -> Vec<ProviderManifest> {
        load_manifests(&[Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../providers"))])
    }

    fn codes(list: &[&str]) -> Vec<String> {
        list.iter().map(|c| c.to_string()).collect()
    }

    #[test]
    fn support_levels_follow_the_model() {
        let all = manifests();
        let level = |id: &str, model: Option<&str>, code: &str| {
            support_level(find(&all, id).unwrap(), model, code)
        };
        assert_eq!(level("soniox", None, "lt"), "strong");
        assert_eq!(level("soniox", None, "en"), "supported");
        assert_eq!(level("soniox", None, "sw"), "unconfirmed");
        assert_eq!(level("deepgram", Some("nova-3"), "lt"), "supported");
        assert_eq!(level("deepgram", Some("nova-3-medical"), "lt"), "unsupported");
        assert_eq!(level("deepgram", Some("nova-3-medical"), "en"), "supported");
        assert_eq!(level("assemblyai", None, "lt"), "unsupported");
        assert_eq!(level("omi", None, "en"), "supported");
        assert_eq!(level("omi", None, "de"), "limited");
        assert_eq!(level("omi", None, "lt"), "unsupported");
        assert_eq!(level("openai_realtime", None, "lt"), "unconfirmed");
        for id in ["gemini_live", "reson8", "elevenlabs_scribe", "speechmatics"] {
            assert_eq!(level(id, None, "lt"), "supported", "{id}");
        }
        assert_eq!(level("reson8", None, "no"), "supported");
    }

    #[test]
    fn every_provider_has_sign_up_information() {
        for m in manifests() {
            assert!(m.signup_url.is_some_and(|u| u.starts_with("https://")), "{}", m.id);
            assert!(m.free_trial.is_some(), "{}", m.id);
            assert!(m.languages.source.is_some(), "{}", m.id);
        }
    }

    #[test]
    fn languages_become_the_providers_own_codes() {
        let all = manifests();
        let value = |id: &str, list: &[&str]| {
            language_value(find(&all, id).unwrap(), &codes(list)).map(|v| v.1)
        };
        assert_eq!(value("gemini_live", &["lt", "en"]), Some(json!(["lt-LT", "en-US"])));
        assert_eq!(value("soniox", &["fi"]), Some(json!(["fi"])));
        assert_eq!(value("reson8", &["no", "en"]), Some(json!("nb")));
        assert_eq!(value("speechmatics", &["zh"]), Some(json!("cmn")));
        assert_eq!(value("assemblyai", &["lt", "en"]), Some(json!(["en"])));
        assert_eq!(value("assemblyai", &["lt"]), None);
    }

    #[test]
    fn language_codes_are_checked() {
        assert_eq!(clean_languages(&codes(&["LT", "lt-LT", "nb"])).unwrap(), ["lt", "no"]);
        assert!(clean_languages(&codes(&["Lithuanian"])).is_err());
    }

    #[test]
    fn switching_restores_each_profile_with_its_later_changes() {
        let all = manifests();
        let mut cfg = AppConfig::default();
        cfg.active_vocabularies = codes(&["work_en.txt", "work_lt.txt"]);
        let soniox = find(&all, "soniox").unwrap();
        set_provider_languages(&mut cfg, soniox, &codes(&["lt", "en"]));
        create(&mut cfg, &all, "EN", "assemblyai", &codes(&["en"])).unwrap();
        assert_eq!((cfg.profiles.len(), cfg.active_profile.as_str()), (2, "EN"));
        assert_eq!(cfg.active_provider, "assemblyai");
        // A change made while EN is active belongs to EN.
        cfg.active_vocabularies = codes(&["work_en.txt"]);

        sync_active(&mut cfg, &all);
        apply(&mut cfg, &all, "Default").unwrap();
        assert_eq!(cfg.active_provider, "soniox");
        assert_eq!(cfg.active_vocabularies.len(), 2);
        assert_eq!(cfg.providers["soniox"]["languages"], json!(["lt", "en"]));

        sync_active(&mut cfg, &all);
        apply(&mut cfg, &all, "EN").unwrap();
        assert_eq!(cfg.active_vocabularies, ["work_en.txt"]);

        assert!(create(&mut cfg, &all, " en ", "soniox", &[]).is_err());
        remove(&mut cfg, &all, "EN").unwrap();
        assert_eq!((cfg.active_profile.as_str(), cfg.active_provider.as_str()), ("Default", "soniox"));
        remove(&mut cfg, &all, "Default").unwrap();
        assert!(cfg.profiles.is_empty() && cfg.active_profile.is_empty());
        assert_eq!(cfg.active_provider, "soniox");
    }
}
