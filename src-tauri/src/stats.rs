//! Dictation counts per month and provider in `stats.json`. Never any text.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::State;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Counts {
    pub dictations: u64,
    pub words: u64,
    pub seconds: f64,
}

/// Month (`2026-12`), then provider.
type Months = BTreeMap<String, BTreeMap<String, Counts>>;

pub struct Stats {
    path: PathBuf,
    lock: Mutex<()>,
}

impl Stats {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            path: data_dir.join("stats.json"),
            lock: Mutex::new(()),
        }
    }

    fn load(&self) -> Result<Months, String> {
        match std::fs::read_to_string(&self.path) {
            Ok(raw) => serde_json::from_str(&raw).map_err(|e| format!("stats.json: {e}")),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Months::new()),
            Err(err) => Err(err.to_string()),
        }
    }

    pub fn add(&self, month: &str, provider: &str, words: u64, seconds: f64) -> Result<(), String> {
        let _guard = self.lock.lock().unwrap();
        let mut months = self.load()?;
        let counts = months
            .entry(month.into())
            .or_default()
            .entry(provider.into())
            .or_default();
        counts.dictations += 1;
        counts.words += words;
        counts.seconds += seconds;
        crate::config::write_json_atomic(&self.path, &months)
    }

    fn clear(&self) -> Result<(), String> {
        let _guard = self.lock.lock().unwrap();
        match std::fs::remove_file(&self.path) {
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(err.to_string()),
            _ => Ok(()),
        }
    }
}

#[tauri::command]
pub fn get_statistics(state: State<'_, crate::AppState>) -> Result<Months, String> {
    state.stats.load()
}

#[tauri::command]
pub fn clear_statistics(state: State<'_, crate::AppState>) -> Result<(), String> {
    state.stats.clear()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_add_up_and_can_be_cleared() {
        let dir = std::env::temp_dir().join(format!("carbonstt-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let stats = Stats::new(&dir);
        stats.add("2026-12", "Soniox", 10, 5.0).unwrap();
        stats.add("2026-12", "Soniox", 5, 2.5).unwrap();
        stats.add("2027-01", "Omi", 1, 1.0).unwrap();
        let months = stats.load().unwrap();
        let expected = Counts {
            dictations: 2,
            words: 15,
            seconds: 7.5,
        };
        assert_eq!(months["2026-12"]["Soniox"], expected);
        assert_eq!(months.len(), 2);
        stats.clear().unwrap();
        assert!(stats.load().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }
}
