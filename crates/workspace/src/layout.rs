// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Workspace-owned persistence for dock and sidebar layout.
//!
//! Layout is runtime/session state, not a user preference. It therefore lives
//! beside the workspace and is persisted independently from `SettingsContent`.

use std::path::{Path, PathBuf};

use labonair_panel::DockPosition;
use serde::{Deserialize, Serialize};

use crate::dock::DockData;

pub(crate) const LAYOUT_FILE: &str = "workspace-layout.json";

/// Persisted workspace chrome state. Tab/pane contents remain in
/// the shared Workspace store; this file only owns the permanent dock
/// arrangement and the primary dock preference.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceLayoutSnapshot {
    pub version: u32,
    pub primary_position: String,
    pub docks: Vec<DockData>,
}

pub const CURRENT_VERSION: u32 = 1;

impl WorkspaceLayoutSnapshot {
    pub fn new(primary_position: DockPosition, docks: Vec<DockData>) -> Self {
        Self {
            version: CURRENT_VERSION,
            primary_position: crate::dock::position_slug(primary_position).to_string(),
            docks,
        }
    }

    pub fn primary_position(&self) -> DockPosition {
        crate::dock::position_from_slug(&self.primary_position).unwrap_or(DockPosition::Left)
    }

    pub fn docks_json(&self) -> String {
        serde_json::to_string(&self.docks).unwrap_or_default()
    }
}

fn layout_path() -> PathBuf {
    labonair_filesystem::paths::config_dir().join(LAYOUT_FILE)
}

/// Load the current workspace layout, falling back to an empty first-run
/// snapshot when the file is absent, invalid, or from an incompatible version.
pub fn load() -> WorkspaceLayoutSnapshot {
    load_from(&layout_path()).unwrap_or_default()
}

/// Persist the current layout. Layout persistence is best-effort because a
/// failed state write must not prevent the workspace from operating.
pub fn save(config_dir: &Path, snapshot: &WorkspaceLayoutSnapshot) {
    if let Err(error) = save_to(&config_dir.join(LAYOUT_FILE), snapshot) {
        tracing::warn!(%error, "failed to persist workspace layout");
    }
}

pub(crate) fn load_from(path: &Path) -> Option<WorkspaceLayoutSnapshot> {
    let raw = std::fs::read_to_string(path).ok()?;
    let snapshot: WorkspaceLayoutSnapshot = serde_json::from_str(&raw).ok()?;
    (snapshot.version == CURRENT_VERSION).then_some(snapshot)
}

fn save_to(path: &Path, snapshot: &WorkspaceLayoutSnapshot) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let raw = serde_json::to_string_pretty(snapshot).map_err(|error| error.to_string())?;
    labonair_util::fs::atomic_write(path, raw.as_bytes(), None).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("labonair-layout-{name}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn layout_round_trips_with_primary_position() {
        let dir = temp_dir("roundtrip");
        let path = dir.join(LAYOUT_FILE);
        let snapshot = WorkspaceLayoutSnapshot::new(DockPosition::Right, vec![]);
        save_to(&path, &snapshot).unwrap();
        assert_eq!(load_from(&path), Some(snapshot));
        let _ = std::fs::remove_dir_all(dir);
    }
}
