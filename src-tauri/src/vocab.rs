use crate::config::{self, AppConfig};
use crate::replace;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use tauri::State;

/// The two folders of user-editable text files. Commands use the vocabularies by default.
#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileKind {
    #[default]
    Vocabulary,
    Replacements,
}

impl FileKind {
    fn dir(self, data_dir: &Path) -> PathBuf {
        match self {
            Self::Vocabulary => config::vocabularies_dir_in(data_dir),
            Self::Replacements => config::replacements_dir_in(data_dir),
        }
    }

    fn active(self, cfg: &mut AppConfig) -> &mut Vec<String> {
        match self {
            Self::Vocabulary => &mut cfg.active_vocabularies,
            Self::Replacements => &mut cfg.active_replacements,
        }
    }

    fn count(self, content: &str) -> usize {
        match self {
            Self::Vocabulary => parse_vocab_text(content).len(),
            Self::Replacements => replace::parse(content).entries.len(),
        }
    }

    fn new_file(self, name: &str) -> String {
        match self {
            Self::Vocabulary => format!("# {name} — one term or short phrase per line.\n# Blank lines and # comments are ignored.\n\n"),
            Self::Replacements => format!("# {name}\n# spoken phrase => replacement\n\n# start words: template\n# [template name]\n# Text of the template, up to the next bracket.\n\n"),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct VocabFileInfo {
    pub name: String,
    pub term_count: usize,
    pub active: bool,
}

/// Parse a plain-text vocabulary file: one term per line, skipping empty lines and `#` comments.
pub fn parse_vocab_text(raw: &str) -> Vec<String> {
    raw.lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(ToString::to_string)
        .collect()
}

/// Load and deduplicate terms across all active files, capped at `max_terms`.
pub fn load_merged_terms(dir: &Path, active_files: &[String], max_terms: usize) -> Vec<String> {
    if max_terms == 0 {
        return Vec::new();
    }
    let mut seen = HashSet::new();
    let mut result = Vec::new();

    for filename in active_files {
        let path = dir.join(filename);
        let Ok(content) = fs::read_to_string(&path) else {
            continue;
        };
        for term in parse_vocab_text(&content) {
            if seen.insert(term.to_lowercase()) {
                result.push(term);
                if result.len() >= max_terms {
                    return result;
                }
            }
        }
    }
    result
}

/// Name without its `.txt` or `.md` ending. `None` for other files.
fn text_file_stem(name: &str) -> Option<&str> {
    let (stem, extension) = name.rsplit_once('.')?;
    ["txt", "md"]
        .iter()
        .any(|e| extension.eq_ignore_ascii_case(e))
        .then_some(stem)
}

fn sanitize_vocab_filename(raw: &str, append_ext: bool) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Filename cannot be empty.".into());
    }
    if trimmed.contains('/') || trimmed.contains('\\') || trimmed.contains("..") {
        return Err("Filename cannot contain path separators or '..'.".into());
    }
    if trimmed
        .chars()
        .any(|c| c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
    {
        return Err("Filename contains invalid characters.".into());
    }

    let candidate = if append_ext && text_file_stem(trimmed).is_none() {
        format!("{trimmed}.txt")
    } else {
        trimmed.to_string()
    };

    let stem = text_file_stem(&candidate).ok_or("The file name must end in .txt or .md.")?;
    if stem.trim().is_empty() || stem.ends_with('.') || stem.ends_with(' ') {
        return Err("Invalid vocabulary filename.".into());
    }

    Ok(candidate)
}

/// `name`, or `name (1)` and so on if the folder already has such a file.
fn free_name(dir: &Path, name: &str) -> String {
    let stem = text_file_stem(name).unwrap_or(name);
    let extension = &name[stem.len()..];
    let mut free = name.to_string();
    let mut number = 0;
    while dir.join(&free).exists() {
        number += 1;
        free = format!("{stem} ({number}){extension}");
    }
    free
}

fn resolve_vocab_path(dir: &Path, filename: &str) -> Result<(String, PathBuf), String> {
    let clean = sanitize_vocab_filename(filename, false)?;
    let path = dir.join(&clean);
    if path.parent() != Some(dir) {
        return Err("Invalid vocabulary path.".into());
    }
    Ok((clean, path))
}

fn list_vocab_files_in(
    kind: FileKind,
    dir: &Path,
    active_files: &[String],
) -> Result<Vec<VocabFileInfo>, String> {
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let active_set: HashSet<String> = active_files.iter().map(|s| s.to_lowercase()).collect();

    let mut files = Vec::new();
    let entries = fs::read_dir(dir).map_err(|e| e.to_string())?;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()).map(ToString::to_string) else {
            continue;
        };
        if text_file_stem(&name).is_none() {
            continue;
        }
        let raw = fs::read_to_string(&path).unwrap_or_default();
        let term_count = kind.count(&raw);
        let active = active_set.contains(&name.to_lowercase());
        files.push(VocabFileInfo {
            name,
            term_count,
            active,
        });
    }

    files.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok(files)
}

fn activate_in_config(
    state: &State<'_, crate::AppState>,
    kind: FileKind,
    name: &str,
) -> Result<(), String> {
    let cfg_snapshot = {
        let mut cfg = state.config.lock().unwrap();
        let active = kind.active(&mut cfg);
        if !active.iter().any(|v| v.eq_ignore_ascii_case(name)) {
            active.push(name.to_string());
        }
        cfg.clone()
    };
    config::save_config_to(&state.data_dir, &cfg_snapshot)
}

#[tauri::command]
pub fn list_vocab_files(
    state: State<'_, crate::AppState>,
    kind: Option<FileKind>,
) -> Result<Vec<VocabFileInfo>, String> {
    let kind = kind.unwrap_or_default();
    let active = kind.active(&mut state.config.lock().unwrap()).clone();
    list_vocab_files_in(kind, &kind.dir(&state.data_dir), &active)
}

#[tauri::command]
pub fn read_vocab_file(
    state: State<'_, crate::AppState>,
    kind: Option<FileKind>,
    name: String,
) -> Result<String, String> {
    let kind = kind.unwrap_or_default();
    let dir = kind.dir(&state.data_dir);
    let (_clean, path) = resolve_vocab_path(&dir, &name)?;
    fs::read_to_string(&path).map_err(|e| format!("Failed to read {name}: {e}"))
}

#[tauri::command]
pub fn save_vocab_file(
    state: State<'_, crate::AppState>,
    kind: Option<FileKind>,
    name: String,
    content: String,
) -> Result<usize, String> {
    let kind = kind.unwrap_or_default();
    let dir = kind.dir(&state.data_dir);
    let (_clean, path) = resolve_vocab_path(&dir, &name)?;
    fs::write(&path, &content).map_err(|e| format!("Failed to save {name}: {e}"))?;
    Ok(kind.count(&content))
}

#[tauri::command]
pub fn create_vocab_file(
    state: State<'_, crate::AppState>,
    kind: Option<FileKind>,
    name: String,
    content: Option<String>,
) -> Result<VocabFileInfo, String> {
    let kind = kind.unwrap_or_default();
    let dir = kind.dir(&state.data_dir);
    let clean = sanitize_vocab_filename(&name, true)?;
    let path = dir.join(&clean);
    if path.exists() {
        return Err(format!("'{clean}' already exists."));
    }
    let body = content.unwrap_or_else(|| kind.new_file(&clean));
    fs::write(&path, &body).map_err(|e| format!("Failed to create {clean}: {e}"))?;
    activate_in_config(&state, kind, &clean)?;

    Ok(VocabFileInfo {
        name: clean,
        term_count: kind.count(&body),
        active: true,
    })
}

#[tauri::command]
pub fn delete_vocab_file(
    state: State<'_, crate::AppState>,
    kind: Option<FileKind>,
    name: String,
) -> Result<(), String> {
    let kind = kind.unwrap_or_default();
    let dir = kind.dir(&state.data_dir);
    let (clean, path) = resolve_vocab_path(&dir, &name)?;
    if path.exists() {
        fs::remove_file(&path).map_err(|e| format!("Failed to delete {clean}: {e}"))?;
    }

    let cfg_snapshot = {
        let mut cfg = state.config.lock().unwrap();
        kind.active(&mut cfg)
            .retain(|v| !v.eq_ignore_ascii_case(&clean));
        cfg.clone()
    };
    config::save_config_to(&state.data_dir, &cfg_snapshot)
}

#[tauri::command]
pub fn import_vocab_file(
    state: State<'_, crate::AppState>,
    kind: Option<FileKind>,
    name: String,
    content: String,
) -> Result<VocabFileInfo, String> {
    let kind = kind.unwrap_or_default();
    let dir = kind.dir(&state.data_dir);
    // Never replaces a file that is already there.
    let clean = free_name(&dir, &sanitize_vocab_filename(&name, true)?);
    fs::write(dir.join(&clean), &content).map_err(|e| format!("Failed to import {clean}: {e}"))?;
    activate_in_config(&state, kind, &clean)?;

    Ok(VocabFileInfo {
        name: clean,
        term_count: kind.count(&content),
        active: true,
    })
}

/// Copy a list into the Downloads folder and return the new path. Web views on macOS and
/// Linux cannot save files themselves.
#[tauri::command]
pub fn export_vocab_file(
    state: State<'_, crate::AppState>,
    kind: Option<FileKind>,
    name: String,
) -> Result<String, String> {
    let kind = kind.unwrap_or_default();
    let dir = kind.dir(&state.data_dir);
    let (clean, path) = resolve_vocab_path(&dir, &name)?;
    let folder = dirs::download_dir()
        .filter(|d| d.is_dir())
        .or_else(dirs::home_dir)
        .ok_or("No Downloads folder found")?;
    let dest = folder.join(free_name(&folder, &clean));
    fs::copy(&path, &dest).map_err(|e| format!("Failed to export {clean}: {e}"))?;
    Ok(dest.to_string_lossy().into_owned())
}

/// Open a file in the system's default text editor.
#[tauri::command]
pub fn open_vocab_file(
    state: State<'_, crate::AppState>,
    kind: Option<FileKind>,
    name: String,
) -> Result<(), String> {
    let dir = kind.unwrap_or_default().dir(&state.data_dir);
    let (clean, path) = resolve_vocab_path(&dir, &name)?;
    if !path.is_file() {
        return Err(format!("{clean} no longer exists"));
    }
    crate::platform::open_in_default_app(&path)
}

fn append_line(path: &Path, line: &str) -> Result<(), String> {
    let mut content = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(err) => return Err(err.to_string()),
    };
    if !content.is_empty() && !content.ends_with('\n') {
        content.push('\n');
    }
    content.push_str(line);
    content.push('\n');
    fs::write(path, content).map_err(|e| e.to_string())
}

fn single_line(text: &str) -> Result<&str, String> {
    let text = text.trim();
    if text.is_empty() || text.contains(['\n', '\r']) || text.starts_with('#') {
        return Err("Enter a word or short phrase".into());
    }
    Ok(text)
}

/// Add a word from History to a vocabulary. `false` if it was already there.
#[tauri::command]
pub fn add_vocab_term(
    state: State<'_, crate::AppState>,
    name: String,
    term: String,
) -> Result<bool, String> {
    let kind = FileKind::Vocabulary;
    let term = single_line(&term)?;
    let (clean, path) = resolve_vocab_path(&kind.dir(&state.data_dir), &name)?;
    let content = fs::read_to_string(&path).map_err(|e| format!("Failed to read {clean}: {e}"))?;
    let known = parse_vocab_text(&content).iter().any(|t| t.to_lowercase() == term.to_lowercase());
    if !known {
        append_line(&path, term)?;
    }
    activate_in_config(&state, kind, &clean)?;
    Ok(!known)
}

const CORRECTIONS_FILE: &str = "corrections.txt";

/// Always write `correct` when `heard` is recognized.
#[tauri::command]
pub fn add_correction(
    state: State<'_, crate::AppState>,
    heard: String,
    correct: String,
) -> Result<(), String> {
    let kind = FileKind::Replacements;
    let (heard, correct) = (single_line(&heard)?, single_line(&correct)?);
    if heard.contains("=>") || heard.starts_with('[') {
        return Err("This phrase cannot be corrected automatically".into());
    }
    let path = kind.dir(&state.data_dir).join(CORRECTIONS_FILE);
    let existing = fs::read_to_string(&path).unwrap_or_default();
    let same = |e: &replace::Entry| !e.template && e.phrase.to_lowercase() == heard.to_lowercase();
    if replace::parse(&existing).entries.iter().any(same) {
        return Err(format!("\"{heard}\" already has a correction in {CORRECTIONS_FILE}"));
    }
    if existing.contains("\n[") || existing.starts_with('[') {
        return Err(format!("Move the templates out of {CORRECTIONS_FILE} first"));
    }
    append_line(&path, &format!("{heard} => {}", correct.replace('\\', "\\\\")))?;
    activate_in_config(&state, kind, CORRECTIONS_FILE)
}

/// Active replacement files as `(name, content)`. A missing file is skipped.
pub fn active_replacements(data_dir: &Path, active: &[String]) -> Vec<(String, String)> {
    let dir = config::replacements_dir_in(data_dir);
    active
        .iter()
        .filter_map(|name| Some((name.clone(), fs::read_to_string(dir.join(name)).ok()?)))
        .collect()
}

#[derive(Debug, Serialize)]
pub struct ReplacementCheck {
    /// Problems in the text being edited.
    errors: Vec<replace::LineError>,
    /// Phrases defined twice in the active files.
    warnings: Vec<String>,
    /// `sample` as it would be inserted.
    result: String,
}

/// Check the editor's content and try a sentence on the active files as saved.
#[tauri::command]
pub fn check_replacements(
    state: State<'_, crate::AppState>,
    content: String,
    sample: String,
) -> ReplacementCheck {
    let (active, words) = {
        let cfg = state.config.lock().unwrap();
        (cfg.active_replacements.clone(), cfg.template_words.clone())
    };
    let files = active_replacements(&state.data_dir, &active);
    let (rules, warnings) = replace::Rules::build(&files, &words);
    ReplacementCheck {
        errors: replace::parse(&content).errors,
        warnings,
        result: rules.apply(&sample).text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_are_text_files_in_the_folder() {
        let name = |raw: &str, append| sanitize_vocab_filename(raw, append);
        assert_eq!(name("notes", true).unwrap(), "notes.txt");
        assert_eq!(name("notes.md", true).unwrap(), "notes.md");
        assert_eq!(name("v1.2", true).unwrap(), "v1.2.txt");
        assert_eq!(name("A.TXT", false).unwrap(), "A.TXT");
        for bad in ["run.exe", "notes", ".txt", "a..txt", "../a.txt", "a\\b.md", "c:a.txt"] {
            assert!(name(bad, false).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_taken_file_name_gets_a_number() {
        let dir = std::env::temp_dir().join(format!("carbonstt-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        assert_eq!(free_name(&dir, "list.txt"), "list.txt");
        fs::write(dir.join("list.txt"), "").unwrap();
        assert_eq!(free_name(&dir, "list.txt"), "list (1).txt");
        fs::write(dir.join("list (1).txt"), "").unwrap();
        assert_eq!(free_name(&dir, "list.txt"), "list (2).txt");
        let _ = fs::remove_dir_all(dir);
    }
}
