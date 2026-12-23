//! Past dictations, kept on disk, in memory or not at all depending on [`HistoryMode`].

use crate::config::{self, HistoryEntry, HISTORY_LIMIT};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Mutex;
use tauri::State;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HistoryMode {
    #[default]
    Keep,
    ClearOnExit,
    /// In memory only.
    Session,
    Off,
}

impl HistoryMode {
    fn on_disk(self) -> bool {
        matches!(self, Self::Keep | Self::ClearOnExit)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryStatus {
    #[default]
    Inserted,
    Discarded,
    /// Kept after an error, an automatic stop or a failed paste.
    NotInserted,
}

struct Inner {
    mode: HistoryMode,
    /// Newest first. Never written to disk, even if the mode changes later.
    memory: Vec<HistoryEntry>,
    /// The last dictation that was not discarded, for re-inserting. Kept in every mode.
    last: Option<String>,
}

pub struct History {
    data_dir: PathBuf,
    inner: Mutex<Inner>,
}

impl History {
    pub fn new(data_dir: PathBuf, mode: HistoryMode) -> Self {
        let history = Self {
            data_dir,
            inner: Mutex::new(Inner {
                mode,
                memory: Vec::new(),
                last: None,
            }),
        };
        // The app may have been killed before it could clear the file.
        history.clear_for_exit();
        history
    }

    pub fn add(&self, provider: &str, text: &str, status: EntryStatus) {
        if text.is_empty() {
            return;
        }
        let mut inner = self.inner.lock().unwrap();
        if status != EntryStatus::Discarded {
            inner.last = Some(text.to_string());
        }
        let entry = HistoryEntry {
            time: chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
            provider: provider.to_string(),
            text: text.to_string(),
            status,
        };
        if inner.mode.on_disk() {
            let mut entries = config::load_history_from(&self.data_dir);
            entries.insert(0, entry);
            if let Err(err) = config::save_history_to(&self.data_dir, &entries) {
                tracing::error!("Could not save history: {err}");
            }
        } else if inner.mode == HistoryMode::Session {
            inner.memory.insert(0, entry);
            inner.memory.truncate(HISTORY_LIMIT);
        }
    }

    /// Change the status of the newest entry with this text.
    pub fn relabel(&self, text: &str, status: EntryStatus) {
        let mut inner = self.inner.lock().unwrap();
        if let Some(entry) = inner.memory.iter_mut().find(|e| e.text == text) {
            entry.status = status;
            return;
        }
        if !inner.mode.on_disk() {
            return;
        }
        let mut entries = config::load_history_from(&self.data_dir);
        if let Some(entry) = entries.iter_mut().find(|e| e.text == text) {
            entry.status = status;
            if let Err(err) = config::save_history_to(&self.data_dir, &entries) {
                tracing::error!("Could not save history: {err}");
            }
        }
    }

    pub fn list(&self) -> Vec<HistoryEntry> {
        let inner = self.inner.lock().unwrap();
        let mut entries = inner.memory.clone();
        if inner.mode.on_disk() {
            entries.extend(config::load_history_from(&self.data_dir));
            // Timestamps sort as text; the sort is stable, so newest stays first within a second.
            entries.sort_by(|a, b| b.time.cmp(&a.time));
            entries.truncate(HISTORY_LIMIT);
        }
        entries
    }

    pub fn last(&self) -> Option<String> {
        self.inner.lock().unwrap().last.clone()
    }

    /// The last dictation, also from before a restart if History was kept.
    pub fn last_or_saved(&self) -> Option<String> {
        self.last().or_else(|| {
            let mut entries = self.list().into_iter();
            Some(entries.find(|e| e.status != EntryStatus::Discarded)?.text)
        })
    }

    pub fn clear(&self) -> Result<(), String> {
        let mut inner = self.inner.lock().unwrap();
        config::delete_history_in(&self.data_dir)?;
        inner.memory.clear();
        inner.last = None;
        Ok(())
    }

    /// Leaving the disk modes deletes the file. Its entries stay visible until the app closes
    /// in session mode. On error the mode is unchanged.
    pub fn set_mode(&self, mode: HistoryMode) -> Result<(), String> {
        let mut inner = self.inner.lock().unwrap();
        if mode == inner.mode {
            return Ok(());
        }
        if !mode.on_disk() {
            let saved = if inner.mode.on_disk() {
                config::load_history_from(&self.data_dir)
            } else {
                Vec::new()
            };
            config::delete_history_in(&self.data_dir)?;
            inner.memory.extend(saved);
            inner.memory.sort_by(|a, b| b.time.cmp(&a.time));
            inner.memory.truncate(HISTORY_LIMIT);
        }
        if mode == HistoryMode::Off {
            inner.memory.clear();
        }
        inner.mode = mode;
        Ok(())
    }

    /// Delete the file unless it is meant to stay.
    pub fn clear_for_exit(&self) {
        if self.inner.lock().unwrap().mode == HistoryMode::Keep {
            return;
        }
        if let Err(err) = config::delete_history_in(&self.data_dir) {
            tracing::error!("Could not clear history: {err}");
        }
    }
}

#[tauri::command]
pub fn get_history(state: State<'_, crate::AppState>) -> Vec<HistoryEntry> {
    state.history.list()
}

#[tauri::command]
pub fn clear_history(state: State<'_, crate::AppState>) -> Result<(), String> {
    state.history.clear()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dir(PathBuf);
    impl Dir {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("carbonstt-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        fn history(&self, mode: HistoryMode) -> History {
            History::new(self.0.clone(), mode)
        }
        fn file_exists(&self) -> bool {
            config::history_path_in(&self.0).exists()
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn texts(history: &History) -> Vec<String> {
        history.list().into_iter().map(|e| e.text).collect()
    }

    #[test]
    fn keep_survives_a_restart() {
        let dir = Dir::new();
        let history = dir.history(HistoryMode::Keep);
        history.add("P", "one", EntryStatus::Inserted);
        history.add("P", "two", EntryStatus::Discarded);
        history.clear_for_exit();
        let reopened = dir.history(HistoryMode::Keep);
        assert_eq!(texts(&reopened), ["two", "one"]);
        assert_eq!(reopened.list()[0].status, EntryStatus::Discarded);
    }

    #[test]
    fn clear_on_exit_clears_at_exit_and_after_a_crash() {
        let dir = Dir::new();
        let history = dir.history(HistoryMode::ClearOnExit);
        history.add("P", "one", EntryStatus::Inserted);
        assert!(dir.file_exists());
        // No clean exit: the next start clears it.
        assert!(texts(&dir.history(HistoryMode::ClearOnExit)).is_empty());
        history.add("P", "two", EntryStatus::Inserted);
        history.clear_for_exit();
        assert!(!dir.file_exists());
    }

    #[test]
    fn session_and_off_never_touch_the_disk() {
        for (mode, shown) in [(HistoryMode::Session, 2), (HistoryMode::Off, 0)] {
            let dir = Dir::new();
            let history = dir.history(mode);
            history.add("P", "said", EntryStatus::NotInserted);
            history.add("P", "dropped", EntryStatus::Discarded);
            history.relabel("said", EntryStatus::Inserted);
            assert_eq!(history.list().len(), shown);
            assert_eq!(history.last().as_deref(), Some("said"));
            assert!(!dir.file_exists());
        }
    }

    #[test]
    fn changing_mode_removes_the_file_but_never_writes_session_text() {
        let dir = Dir::new();
        let history = dir.history(HistoryMode::Keep);
        history.add("P", "saved", EntryStatus::Inserted);
        history.set_mode(HistoryMode::Session).unwrap();
        assert!(!dir.file_exists());
        history.add("P", "private", EntryStatus::Inserted);
        assert_eq!(history.list().len(), 2);

        history.set_mode(HistoryMode::Keep).unwrap();
        history.add("P", "later", EntryStatus::Inserted);
        assert_eq!(history.list().len(), 3);
        let on_disk = config::load_history_from(&dir.0);
        assert_eq!(on_disk.len(), 1);
        assert_eq!(on_disk[0].text, "later");

        history.set_mode(HistoryMode::Off).unwrap();
        assert!(history.list().is_empty() && !dir.file_exists());
    }

    #[test]
    fn clear_and_relabel() {
        let dir = Dir::new();
        let history = dir.history(HistoryMode::Keep);
        history.add("P", "a", EntryStatus::NotInserted);
        history.relabel("a", EntryStatus::Inserted);
        assert_eq!(history.list()[0].status, EntryStatus::Inserted);
        history.clear().unwrap();
        assert!(history.list().is_empty() && history.last().is_none());
    }

    #[test]
    fn entries_from_older_versions_load() {
        let dir = Dir::new();
        let old = r#"[{"time": "2026-01-01 10:00:00", "provider": "P", "text": "old"}]"#;
        std::fs::write(config::history_path_in(&dir.0), old).unwrap();
        let entry = &dir.history(HistoryMode::Keep).list()[0];
        assert_eq!((entry.text.as_str(), entry.status), ("old", EntryStatus::Inserted));
    }
}
