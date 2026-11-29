// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! FIFO off-thread persistence for the palette's MRU and learning history.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::{Arc, Mutex};

use crate::{learning, recent};

#[derive(Clone, Default)]
pub(crate) struct PersistenceQueue(Arc<Mutex<QueueState>>);

#[derive(Default)]
struct QueueState {
    pending: VecDeque<PersistOperation>,
    running: bool,
}

pub(crate) enum PersistOperation {
    SaveRecents(Vec<&'static str>),
    SaveLearning(learning::LearningProfile),
    ClearHistory,
}

pub(crate) enum PersistOutput {
    Saved,
    Cleared(Result<(), String>),
}

impl PersistenceQueue {
    /// Queue an operation and return true when a worker should be started.
    pub(crate) fn enqueue(&self, operation: PersistOperation) -> bool {
        let mut state = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.pending.push_back(operation);
        if state.running {
            false
        } else {
            state.running = true;
            true
        }
    }

    /// Return the next operation, marking the queue idle atomically when empty.
    pub(crate) fn take_next(&self) -> Option<PersistOperation> {
        let mut state = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match state.pending.pop_front() {
            Some(operation) => Some(operation),
            None => {
                state.running = false;
                None
            }
        }
    }
}

pub(crate) fn load() -> (Vec<String>, learning::LearningProfile) {
    let recent_names = recent::load_names(&recent::path());
    let profile = std::fs::read_to_string(learning_path())
        .map(|raw| learning::LearningProfile::from_json(&raw, learning::now_unix_ms()))
        .unwrap_or_default();
    (recent_names, profile)
}

pub(crate) fn execute(operation: PersistOperation) -> PersistOutput {
    execute_at(operation, &learning_path(), &recent::path())
}

fn execute_at(
    operation: PersistOperation,
    learning_path: &Path,
    recent_path: &Path,
) -> PersistOutput {
    match operation {
        PersistOperation::SaveRecents(names) => {
            if let Err(error) = recent::save_names(recent_path, &names) {
                tracing::warn!(%error, "could not persist command palette recents");
            }
            PersistOutput::Saved
        }
        PersistOperation::SaveLearning(profile) => {
            if let Err(error) = save_learning_to(learning_path, &profile) {
                tracing::warn!(%error, "could not persist command palette learning history");
            }
            PersistOutput::Saved
        }
        PersistOperation::ClearHistory => {
            PersistOutput::Cleared(clear_history_paths(learning_path, recent_path))
        }
    }
}

fn learning_path() -> std::path::PathBuf {
    labonair_filesystem::paths::config_dir().join("command-palette-learning.json")
}

fn save_learning_to(path: &Path, profile: &learning::LearningProfile) -> Result<(), String> {
    let json = profile.to_json().map_err(|error| error.to_string())?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let temporary = path.with_extension("json.tmp");
    std::fs::write(&temporary, json).map_err(|error| error.to_string())?;
    std::fs::rename(&temporary, path).map_err(|error| error.to_string())
}

fn clear_history_paths(learning_path: &Path, recent_path: &Path) -> Result<(), String> {
    let mut failure = None;
    for path in [learning_path, recent_path] {
        if let Err(error) = remove_if_present(path) {
            failure.get_or_insert_with(|| error.to_string());
        }
    }
    failure.map_or(Ok(()), Err)
}

fn remove_if_present(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use labonair_command_palette_core::{CommandContext, CommandId};

    #[test]
    fn fifo_writer_keeps_clear_after_queued_saves() {
        let queue = PersistenceQueue::default();
        assert!(queue.enqueue(PersistOperation::SaveRecents(vec!["tab::NewTerminal"])));
        assert!(!queue.enqueue(PersistOperation::ClearHistory));
        assert!(matches!(
            queue.take_next(),
            Some(PersistOperation::SaveRecents(_))
        ));
        assert!(matches!(
            queue.take_next(),
            Some(PersistOperation::ClearHistory)
        ));
        assert!(queue.take_next().is_none());
        assert!(queue.enqueue(PersistOperation::SaveRecents(vec![])));
    }

    #[test]
    fn saves_learning_atomically_and_clear_removes_both_histories() {
        let dir = std::env::temp_dir().join(format!("lb-palette-persist-{}", std::process::id()));
        let learning_path = dir.join("command-palette-learning.json");
        let recent_path = dir.join("command-palette-recent.json");
        let mut profile = learning::LearningProfile::default();
        profile.record(
            CommandId::Find,
            "find symbols",
            Some(CommandContext::Editor),
            100,
        );

        save_learning_to(&learning_path, &profile).unwrap();
        let loaded = learning::LearningProfile::from_json(
            &std::fs::read_to_string(&learning_path).unwrap(),
            100,
        );
        assert_eq!(loaded, profile);
        recent::save_names(&recent_path, &[CommandId::Find.action_name()]).unwrap();
        clear_history_paths(&learning_path, &recent_path).unwrap();
        assert!(!learning_path.exists());
        assert!(!recent_path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn clear_queued_after_an_in_flight_save_does_not_restore_history() {
        let dir = std::env::temp_dir().join(format!("lb-palette-race-{}", std::process::id()));
        let learning_path = dir.join("command-palette-learning.json");
        let recent_path = dir.join("command-palette-recent.json");
        let mut profile = learning::LearningProfile::default();
        profile.record(CommandId::Find, "find", None, 100);
        let queue = PersistenceQueue::default();
        assert!(queue.enqueue(PersistOperation::SaveLearning(profile)));
        assert!(!queue.enqueue(PersistOperation::ClearHistory));

        while let Some(operation) = queue.take_next() {
            execute_at(operation, &learning_path, &recent_path);
        }
        assert!(!learning_path.exists());
        assert!(!recent_path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
