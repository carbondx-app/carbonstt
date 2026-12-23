pub mod generic_ws;
pub mod settings;

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderManifest {
    pub id: String,
    pub display_name: String,
    pub description: Option<String>,
    pub docs_url: Option<String>,
    pub free_trial: Option<String>,
    pub signup_url: Option<String>,
    /// Position among providers that support a language equally well; lowest first.
    pub suggest_order: Option<u32>,
    /// What it is good for, in a few words.
    pub highlight: Option<String>,
    /// Languages the two settings above apply to. Default: all.
    pub suggest_for: Option<Vec<String>>,
    #[serde(default)]
    pub languages: LanguageSupport,
    #[serde(default = "default_driver")]
    pub driver: String,
    pub audio: AudioSpec,
    pub connection: ConnectionSpec,
    #[serde(default)]
    pub vocabulary: VocabularySpec,
    pub protocol: ProtocolSpec,
    #[serde(default)]
    pub fields: Vec<FieldSpec>,
}

/// Which languages the provider supports, from its own documentation.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LanguageSupport {
    /// Defaults to the options of the language field.
    pub supported: Option<Vec<String>>,
    /// Languages not listed are not supported, rather than unconfirmed.
    pub complete: bool,
    pub strong: Vec<String>,
    pub limited: Vec<String>,
    /// Complete lists of models that differ.
    pub models: HashMap<String, Vec<String>>,
    pub note: Option<String>,
    pub source: Option<String>,
    pub checked: Option<String>,
}

fn default_driver() -> String {
    "generic_ws".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioSpec {
    pub sample_rate: u32,
    pub channels: u16,
    pub encoding: String,
    pub chunk_ms: u32,
    pub transport: String, // "binary" | "json_base64"
    pub audio_frame_template: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectionSpec {
    pub url: String,
    pub preflight_url: Option<String>,
    #[serde(default)]
    pub needs_ready: bool,
    #[serde(default)]
    pub confirms_flush: bool,
    /// The confirmation may be missing when there was nothing left to transcribe.
    #[serde(default)]
    pub flush_reply_optional: bool,
    pub keepalive_interval_secs: Option<u64>,
    pub keepalive_frame: Option<String>,
    #[serde(default)]
    pub headers: HashMap<String, String>,
    #[serde(default)]
    pub query_params: HashMap<String, QueryParamSpec>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QueryParamSpec {
    pub value: String,
    #[serde(default)]
    pub omit_if_empty: bool,
    /// `value` is a JSON list; send the parameter once per item.
    #[serde(default)]
    pub repeat: bool,
    pub when_bool: Option<String>,
    pub max_len: Option<usize>,
    pub when_field_in: Option<WhenFieldIn>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WhenFieldIn {
    pub field: String,
    pub values: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct VocabularySpec {
    #[serde(default)]
    pub supported: bool,
    #[serde(default)]
    pub max_terms: usize,
    #[serde(default)]
    pub format: String, // "json_array" | "csv" | "none"
    /// Characters the provider rejects; removed from terms.
    #[serde(default)]
    pub strip_chars: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProtocolSpec {
    #[serde(default)]
    pub outgoing: OutgoingProtocol,
    pub incoming: IncomingProtocol,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct OutgoingProtocol {
    pub on_open: Option<String>,
    pub on_open_if_vocab: Option<String>,
    pub flush: Option<String>,
    pub terminate: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IncomingProtocol {
    pub mode: String, // "json_events" | "soniox_tokens" | "gemini_bidi"
    pub event_type_path: Option<String>,
    pub partial_mode: Option<String>,
    pub error_path: Option<String>,
    /// A final message with `true` here also confirms the flush.
    pub flush_complete_path: Option<String>,
    #[serde(default)]
    pub events: HashMap<String, IncomingEventRule>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IncomingEventRule {
    pub match_value: String,
    pub condition_path: Option<String>,
    pub condition_equals: Option<bool>,
    #[serde(default)]
    pub condition_missing_as_true: bool,
    pub text_path: Option<String>,
    pub fallback_text_path: Option<String>,
    pub message_path: Option<String>,
    pub fallback_message_path: Option<String>,
    pub static_text: Option<String>,
    pub prefix: Option<String>,
    pub suffix: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FieldSpec {
    pub key: String,
    pub label: String,
    #[serde(rename = "type")]
    pub field_type: String,
    #[serde(default)]
    pub required: bool,
    pub default: Option<toml::Value>,
    pub options: Option<Vec<toml::Value>>,
    /// Former options that no longer work; a saved one falls back to the default.
    #[serde(default)]
    pub retired: Vec<String>,
    pub placeholder: Option<String>,
    pub help: Option<String>,
    pub min: Option<i64>,
    pub max: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProviderSummary {
    pub id: String,
    pub display_name: String,
    pub description: Option<String>,
    pub vocabulary_supported: bool,
    pub vocabulary_max_terms: usize,
    pub active: bool,
    pub fields: Vec<serde_json::Value>,
}

impl From<&ProviderManifest> for ProviderSummary {
    fn from(m: &ProviderManifest) -> Self {
        let fields = m
            .fields
            .iter()
            .filter_map(|f| serde_json::to_value(f).ok())
            .collect();
        Self {
            id: m.id.clone(),
            display_name: m.display_name.clone(),
            description: m.description.clone(),
            vocabulary_supported: m.vocabulary.supported,
            vocabulary_max_terms: m.vocabulary.max_terms,
            active: false,
            fields,
        }
    }
}

/// Load all `.toml` provider manifests from `dirs` in priority order (later dirs override earlier).
pub fn load_manifests(dirs: &[&Path]) -> Vec<ProviderManifest> {
    let mut map: HashMap<String, ProviderManifest> = HashMap::new();
    for dir in dirs {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("toml") {
                continue;
            }
            if let Ok(raw) = fs::read_to_string(&path) {
                match toml::from_str::<ProviderManifest>(&raw) {
                    Ok(manifest) => {
                        map.insert(manifest.id.clone(), manifest);
                    }
                    Err(err) => {
                        tracing::error!("Failed to parse provider manifest {:?}: {}", path, err);
                    }
                }
            }
        }
    }
    let mut list: Vec<ProviderManifest> = map.into_values().collect();
    list.sort_by(|a, b| a.display_name.to_lowercase().cmp(&b.display_name.to_lowercase()));
    list
}

/// Variables available to `{{name}}` placeholders in manifests.
#[derive(Debug, Clone, Default)]
pub struct TemplateContext {
    vars: HashMap<String, TemplateVar>,
}

#[derive(Debug, Clone)]
enum TemplateVar {
    Text(String),
    /// Already valid JSON; never escaped.
    Json(String),
}

impl TemplateContext {
    pub fn set_text(&mut self, name: &str, value: impl Into<String>) {
        self.vars.insert(name.into(), TemplateVar::Text(value.into()));
    }

    pub fn set_json(&mut self, name: &str, value: impl Into<String>) {
        self.vars.insert(name.into(), TemplateVar::Json(value.into()));
    }

    /// Plain substitution, for URLs, headers and query parameters.
    pub fn render(&self, template: &str) -> String {
        self.substitute(template, false)
    }

    /// Substitution inside a JSON frame: text is escaped, and a `"key": "{{empty}}"`
    /// member is left out so providers do not receive blank settings. A quoted list
    /// (`"key": "{{languages_json_array}}"`) is left out if empty and unquoted otherwise.
    pub fn render_json(&self, template: &str) -> String {
        const OMIT: &str = "__carbonstt_omit__";
        let mut source = template.to_string();
        let mut omitting = false;
        for (name, var) in &self.vars {
            let whole = format!("\"{{{{{name}}}}}\"");
            if !source.contains(&whole) {
                continue;
            }
            let empty = match var {
                TemplateVar::Text(v) => v.is_empty(),
                TemplateVar::Json(v) => v == "[]",
            };
            if empty {
                source = source.replace(&whole, &format!("\"{OMIT}\""));
                omitting = true;
            } else if matches!(var, TemplateVar::Json(_)) {
                source = source.replace(&whole, whole.trim_matches('"'));
            }
        }
        let rendered = self.substitute(&source, true);
        if !omitting {
            return rendered;
        }
        match serde_json::from_str::<serde_json::Value>(&rendered) {
            Ok(mut value) => {
                prune(&mut value, OMIT);
                value.to_string()
            }
            Err(_) => rendered,
        }
    }

    /// Single pass, so placeholders inside substituted values are not expanded.
    fn substitute(&self, template: &str, json: bool) -> String {
        let mut out = String::with_capacity(template.len());
        let mut rest = template;
        while let Some(start) = rest.find("{{") {
            out.push_str(&rest[..start]);
            let after = &rest[start + 2..];
            let name_len = after
                .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .unwrap_or(after.len());
            if name_len == 0 || !after[name_len..].starts_with("}}") {
                out.push('{');
                rest = &rest[start + 1..];
                continue;
            }
            let name = &after[..name_len];
            if name == "request_id" {
                out.push_str(&uuid::Uuid::new_v4().to_string());
            } else {
                match self.vars.get(name) {
                    Some(TemplateVar::Text(v)) if json => {
                        let quoted = serde_json::Value::from(v.as_str()).to_string();
                        out.push_str(&quoted[1..quoted.len() - 1]);
                    }
                    Some(TemplateVar::Text(v) | TemplateVar::Json(v)) => out.push_str(v),
                    None => {}
                }
            }
            rest = &after[name_len + 2..];
        }
        out.push_str(rest);
        out
    }
}

/// Remove omitted members, plus `{"key": ..}` pairs that lost their `"value"`.
fn prune(value: &mut serde_json::Value, omit: &str) {
    match value {
        serde_json::Value::Object(map) => {
            map.retain(|_, v| v.as_str() != Some(omit));
            map.values_mut().for_each(|v| prune(v, omit));
        }
        serde_json::Value::Array(items) => {
            items.retain_mut(|item| {
                let had_value = item.get("value").is_some();
                prune(item, omit);
                item.as_str() != Some(omit)
                    && !(had_value && item.get("key").is_some() && item.get("value").is_none())
            });
        }
        _ => {}
    }
}
