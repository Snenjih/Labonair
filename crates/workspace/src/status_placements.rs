// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The `statusBarItemPlacements` blob.
//!
//! The titlebar and the statusbar both render from their own registries, keyed by an
//! arbitrary `&'static str` id; the titlebar has no moveable items. This module is the
//! statusbar-only placement store: it converts between the persisted JSON blob
//! (`{ itemId: { side, hidden } }`) and [`labonair_panel::StatusPlacement`], for whatever
//! ids the running [`labonair_panel::StatusItemRegistry`] happens to have registered.
//!
//! This module owns both the JSON conversion and the atomic persistence of the
//! live status-bar layout. It is deliberately separate from value Settings:
//! placement and panel-toggle state is workspace chrome state.

use std::collections::HashMap;
use std::path::Path;

use gpui::Global;
use serde_json::{Map, Value};

use labonair_panel::{StatusPlacement, StatusSide};

/// Bumped whenever any window persists a status-bar placement change, so
/// every other window's [`crate::status_bar::StatusBar`] re-reads the blob
/// from disk (`cx.observe_global`) and stays in sync across windows.
#[derive(Default)]
pub struct StatusBarLayoutTick(pub u64);

impl Global for StatusBarLayoutTick {}

fn side_as_str(side: StatusSide) -> &'static str {
    match side {
        StatusSide::Left => "left",
        StatusSide::Right => "right",
    }
}

fn side_from_str(s: &str) -> Option<StatusSide> {
    match s {
        "left" => Some(StatusSide::Left),
        "right" => Some(StatusSide::Right),
        _ => None,
    }
}

/// Parse the persisted `statusBarItemPlacements` blob into an override table
/// keyed by item id. Entries for ids nobody registered are kept (harmless —
/// [`labonair_panel::StatusItemRegistry::resolve_side`] simply never looks
/// them up) so a placement set while a plugin/panel was temporarily absent
/// isn't lost.
pub fn overrides_from_blob(blob: &Map<String, Value>) -> HashMap<String, StatusPlacement> {
    let mut out = HashMap::new();
    for (id, raw) in blob {
        let resolved_id = match id.as_str() {
            "cursor-position" if blob.contains_key("editor-status") => continue,
            "cursor-position" => "editor-status",
            _ => id.as_str(),
        };
        let side = raw
            .get("side")
            .and_then(Value::as_str)
            .and_then(side_from_str)
            .unwrap_or(StatusSide::Right);
        let hidden = raw.get("hidden").and_then(Value::as_bool).unwrap_or(false);
        out.insert(resolved_id.to_string(), StatusPlacement { side, hidden });
    }
    out
}

/// JSON patch for one status-bar placement update — only the keys that
/// changed, so an unrelated concurrent write to the same item's other field
/// is never clobbered.
pub fn placement_patch(side: Option<StatusSide>, hidden: Option<bool>) -> Value {
    let mut obj = Map::new();
    if let Some(s) = side {
        obj.insert(
            "side".to_string(),
            Value::String(side_as_str(s).to_string()),
        );
    }
    if let Some(h) = hidden {
        obj.insert("hidden".to_string(), Value::Bool(h));
    }
    Value::Object(obj)
}

use labonair_settings_json::config_file::{self, CONFIG_FILE};

const STATUS_BAR_PLACEMENTS_KEY: &str = "statusBarItemPlacements";
const PANEL_TOGGLE_VISIBILITY_KEY: &str = "panelToggleVisibility";

fn read_config_from(dir: &Path) -> Map<String, Value> {
    config_file::read(&dir.join(CONFIG_FILE)).unwrap_or_else(|error| {
        tracing::warn!(%error, "ignoring unreadable config");
        Map::new()
    })
}

fn update_object(
    dir: &Path,
    key: &str,
    change: impl FnOnce(&mut Map<String, Value>),
) -> Result<(), String> {
    config_file::update(&dir.join(CONFIG_FILE), |config| {
        let mut object = config
            .get(key)
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        change(&mut object);
        config.insert(key.to_string(), Value::Object(object));
    })
}

/// Load current status-bar placement overrides from the workspace config.
pub fn status_bar_item_placements_load() -> Map<String, Value> {
    status_bar_item_placements_load_from(&labonair_filesystem::paths::config_dir())
}

fn status_bar_item_placements_load_from(dir: &Path) -> Map<String, Value> {
    read_config_from(dir)
        .get(STATUS_BAR_PLACEMENTS_KEY)
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

/// Atomically merge one status-bar placement patch into the shared config.
pub async fn set_status_bar_item_placement(item_id: String, patch: Value) -> Result<(), String> {
    set_status_bar_item_placement_in(&labonair_filesystem::paths::config_dir(), item_id, patch)
}

fn set_status_bar_item_placement_in(
    dir: &Path,
    item_id: String,
    patch: Value,
) -> Result<(), String> {
    update_object(dir, STATUS_BAR_PLACEMENTS_KEY, |placements| {
        let mut entry = placements
            .get(&item_id)
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        if let Some(patch) = patch.as_object() {
            for (key, value) in patch {
                entry.insert(key.clone(), value.clone());
            }
        }
        placements.insert(item_id, Value::Object(entry));
    })
}

/// Load panel-toggle visibility overrides. Missing panels are visible.
pub fn panel_toggle_visibility_load() -> Map<String, Value> {
    panel_toggle_visibility_load_from(&labonair_filesystem::paths::config_dir())
}

fn panel_toggle_visibility_load_from(dir: &Path) -> Map<String, Value> {
    read_config_from(dir)
        .get(PANEL_TOGGLE_VISIBILITY_KEY)
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

/// Atomically persist one panel-toggle visibility value.
pub(crate) fn set_panel_toggle_visibility_in(
    dir: &Path,
    name: String,
    visible: bool,
) -> Result<(), String> {
    update_object(dir, PANEL_TOGGLE_VISIBILITY_KEY, |visibility| {
        visibility.insert(name, Value::Bool(visible));
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn temp_config_dir(label: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "labonair-status-placements-{label}-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn overrides_from_blob_parses_known_keys() {
        let mut blob = Map::new();
        blob.insert("cwd".to_string(), json!({ "side": "left", "hidden": true }));
        blob.insert("jump-hosts".to_string(), json!({ "side": "right" }));
        let overrides = overrides_from_blob(&blob);

        assert_eq!(
            overrides.get("cwd"),
            Some(&StatusPlacement {
                side: StatusSide::Left,
                hidden: true,
            })
        );
        // Missing `hidden` defaults to visible.
        assert_eq!(
            overrides.get("jump-hosts"),
            Some(&StatusPlacement {
                side: StatusSide::Right,
                hidden: false,
            })
        );
        assert!(!overrides.contains_key("missing"));
    }

    #[test]
    fn overrides_from_blob_ignores_garbage_side() {
        let mut blob = Map::new();
        blob.insert("weird".to_string(), json!({ "side": "up" }));
        let overrides = overrides_from_blob(&blob);
        // Unparseable side falls back to the right cluster rather than
        // panicking or dropping the entry.
        assert_eq!(
            overrides.get("weird"),
            Some(&StatusPlacement {
                side: StatusSide::Right,
                hidden: false,
            })
        );
    }

    #[test]
    fn replacing_cursor_status_item_preserves_its_saved_placement() {
        let mut blob = Map::new();
        blob.insert(
            "cursor-position".to_string(),
            json!({ "side": "left", "hidden": true }),
        );
        let overrides = overrides_from_blob(&blob);
        assert_eq!(
            overrides.get("editor-status"),
            Some(&StatusPlacement {
                side: StatusSide::Left,
                hidden: true,
            })
        );

        blob.insert(
            "editor-status".to_string(),
            json!({ "side": "right", "hidden": false }),
        );
        let overrides = overrides_from_blob(&blob);
        assert_eq!(
            overrides.get("editor-status"),
            Some(&StatusPlacement {
                side: StatusSide::Right,
                hidden: false,
            })
        );
    }

    #[test]
    fn placement_patch_only_includes_set_fields() {
        let p = placement_patch(Some(StatusSide::Left), None);
        assert_eq!(p, json!({ "side": "left" }));
        let p = placement_patch(None, Some(true));
        assert_eq!(p, json!({ "hidden": true }));
        let p = placement_patch(Some(StatusSide::Right), Some(false));
        assert_eq!(p, json!({ "side": "right", "hidden": false }));
    }

    #[test]
    fn status_placement_persistence_merges_partial_updates() {
        let dir = temp_config_dir("status");

        set_status_bar_item_placement_in(
            &dir,
            "cwd".to_string(),
            json!({ "side": "left", "hidden": true }),
        )
        .unwrap();
        set_status_bar_item_placement_in(&dir, "cwd".to_string(), json!({ "hidden": false }))
            .unwrap();

        let loaded = status_bar_item_placements_load_from(&dir);
        assert_eq!(
            loaded.get("cwd"),
            Some(&json!({ "side": "left", "hidden": false }))
        );

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn panel_visibility_persistence_preserves_other_panels() {
        let dir = temp_config_dir("panels");

        set_panel_toggle_visibility_in(&dir, "snippets".to_string(), false).unwrap();
        set_panel_toggle_visibility_in(&dir, "ai".to_string(), true).unwrap();

        let loaded = panel_toggle_visibility_load_from(&dir);
        assert_eq!(loaded.get("snippets"), Some(&json!(false)));
        assert_eq!(loaded.get("ai"), Some(&json!(true)));

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn writers_keep_comments_and_foreign_keys() {
        let dir = temp_config_dir("comments");
        let path = dir.join(CONFIG_FILE);
        std::fs::write(&path, "{\n  // mine\n  \"theme\": \"dark\",\n}\n").unwrap();

        set_status_bar_item_placement_in(&dir, "cwd".to_string(), json!({ "hidden": true }))
            .unwrap();
        set_panel_toggle_visibility_in(&dir, "ai".to_string(), false).unwrap();

        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("// mine"), "{text}");
        assert_eq!(read_config_from(&dir)["theme"], "dark");
        let _ = std::fs::remove_dir_all(dir);
    }
}
