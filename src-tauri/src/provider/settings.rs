//! Per-provider user settings: manifest defaults merged with `config.json`.
//! Secret fields never pass through `config.json`.

use super::{FieldSpec, ProviderManifest};
use serde_json::Value;
use std::collections::HashMap;

pub type Values = HashMap<String, Value>;

pub fn effective_values(manifest: &ProviderManifest, saved: Option<&Values>) -> Values {
    manifest
        .fields
        .iter()
        .filter(|f| f.field_type != "secret")
        .filter_map(|f| effective_value(f, saved).map(|v| (f.key.clone(), v)))
        .collect()
}

fn effective_value(field: &FieldSpec, saved: Option<&Values>) -> Option<Value> {
    saved
        .and_then(|s| s.get(&field.key))
        .filter(|v| !v.as_str().is_some_and(|v| field.retired.iter().any(|r| r == v)))
        .cloned()
        .or_else(|| field.default.as_ref().and_then(|d| serde_json::to_value(d).ok()))
}

/// Merge edited `incoming` values into `saved`. Returns the secrets to write separately.
/// A `null` value removes the override so the manifest default applies again.
/// Unknown keys are ignored; `saved` is untouched if any value has the wrong type.
pub fn apply_values(
    manifest: &ProviderManifest,
    saved: &mut Values,
    incoming: &Values,
) -> Result<Vec<(String, String)>, String> {
    let mut next = saved.clone();
    let mut secrets = Vec::new();
    for field in &manifest.fields {
        // Secrets must never persist in config.json, even if hand-edited in.
        if field.field_type == "secret" {
            next.remove(&field.key);
        }
        let Some(value) = incoming.get(&field.key) else {
            continue;
        };
        if value.is_null() {
            next.remove(&field.key);
            continue;
        }
        let valid = match field.field_type.as_str() {
            "bool" => value.is_boolean(),
            "number" => value.is_i64() || value.is_u64(),
            "multi_select" => value
                .as_array()
                .is_some_and(|a| a.iter().all(Value::is_string)),
            _ => value.is_string(),
        };
        if !valid {
            return Err(format!("Invalid value for \"{}\"", field.label));
        }
        if field.field_type == "secret" {
            let text = value.as_str().unwrap_or_default();
            secrets.push((field.key.clone(), text.to_string()));
        } else if field.field_type == "number" {
            let mut n = value.as_i64().unwrap_or(i64::MAX);
            if let Some(min) = field.min {
                n = n.max(min);
            }
            if let Some(max) = field.max {
                n = n.min(max);
            }
            next.insert(field.key.clone(), Value::from(n));
        } else {
            next.insert(field.key.clone(), value.clone());
        }
    }
    *saved = next;
    Ok(secrets)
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

    fn manifest(id: &str) -> ProviderManifest {
        manifests().into_iter().find(|m| m.id == id).unwrap()
    }

    fn values(v: Value) -> Values {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn all_shipped_manifests_load() {
        assert_eq!(manifests().len(), 9);
    }

    #[test]
    fn saved_values_override_defaults_and_secrets_are_excluded() {
        let saved = values(json!({"model": "custom", "api_key": "leak"}));
        let out = effective_values(&manifest("soniox"), Some(&saved));
        assert_eq!(out["model"], json!("custom"));
        assert_eq!(out["languages"], json!([]));
        assert_eq!(out["diarize"], json!(false));
        assert!(!out.contains_key("api_key"));
    }

    #[test]
    fn retired_choices_fall_back_to_the_default() {
        for (id, key, old, new) in [
            ("assemblyai", "speech_model", "whisper-rt", "assemblyai-stt-3-7-realtime"),
            ("elevenlabs_scribe", "model_id", "scribe_v2_realtime", "scribe_v3_live"),
            (
                "gemini_live",
                "model",
                "models/gemini-3.5-transcribe-live",
                "models/gemini-transcribe-live-1",
            ),
            ("omi", "model", "omi-medical-1", "omi-medical-2"),
            ("openai_realtime", "model", "gpt-4o-transcribe", "gpt-live-transcribe"),
            ("reson8", "model", "resonant-1", "rumble-2"),
        ] {
            let m = manifest(id);
            let out = effective_values(&m, Some(&values(json!({key: old}))));
            assert_eq!(out[key], json!(new), "{id}");
            // Any other value is the user's own choice, even if the manifest does not list it.
            let out = effective_values(&m, Some(&values(json!({key: "custom"}))));
            assert_eq!(out[key], json!("custom"), "{id}");
        }
    }

    #[test]
    fn apply_splits_secrets_and_ignores_unknown_keys() {
        let mut saved = values(json!({"api_key": "stale"}));
        let incoming = values(json!({"api_key": "k", "diarize": true, "bogus": 1}));
        let secrets = apply_values(&manifest("soniox"), &mut saved, &incoming).unwrap();
        assert_eq!(secrets, vec![("api_key".to_string(), "k".to_string())]);
        assert_eq!(saved, values(json!({"diarize": true})));
    }

    #[test]
    fn apply_clamps_numbers_and_blank_restores_default() {
        let m = manifest("assemblyai");
        let mut saved = Values::new();
        apply_values(&m, &mut saved, &values(json!({"max_turn_silence": 99999}))).unwrap();
        assert_eq!(saved["max_turn_silence"], json!(10000));
        apply_values(&m, &mut saved, &values(json!({"max_turn_silence": null}))).unwrap();
        assert!(!saved.contains_key("max_turn_silence"));
    }

    #[test]
    fn apply_rejects_wrong_type() {
        let mut saved = Values::new();
        let bad = values(json!({"diarize": "yes"}));
        assert!(apply_values(&manifest("soniox"), &mut saved, &bad).is_err());
        assert!(saved.is_empty());
    }
}
