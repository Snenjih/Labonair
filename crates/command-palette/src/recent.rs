// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! "Recently used" commands: a most-recently-used list persisted as stable
//! action names in `command-palette-recent.json` (config dir).
//!
//! Names (not ids) are stored so commands contributed by any owner crate
//! round-trip; they are resolved against the live command list when the
//! palette receives its data. All disk access is off the UI thread (see the
//! callers in `view`).

use std::path::{Path, PathBuf};

use labonair_command_palette_core::CommandId;

pub(crate) fn path() -> PathBuf {
    labonair_filesystem::paths::config_dir().join("command-palette-recent.json")
}

/// Move `id` to the front of the MRU list: deduplicated, capped at `max`.
pub(crate) fn mru_push(list: &mut Vec<CommandId>, id: CommandId, max: usize) {
    list.retain(|&r| r != id);
    list.insert(0, id);
    list.truncate(max);
}

/// Read persisted action names; a missing or corrupt file is an empty list.
pub(crate) fn load_names(path: &Path) -> Vec<String> {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

pub(crate) fn save_names(path: &Path, names: &[&'static str]) -> std::io::Result<()> {
    let json = serde_json::to_string(names).map_err(std::io::Error::other)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    labonair_util::fs::atomic_write(path, json.as_bytes(), None)
}

/// Resolve persisted names to ids. `lookup` is the live registry (owner ids);
/// names it does not know fall back to the built-in table and are otherwise
/// dropped (a removed command must not resurrect).
pub(crate) fn resolve(
    names: &[String],
    lookup: &std::collections::HashMap<&str, CommandId>,
) -> Vec<CommandId> {
    names
        .iter()
        .filter_map(|name| {
            let canonical =
                labonair_command_palette_core::canonical_action_name(name).unwrap_or(name.as_str());
            lookup
                .get(canonical)
                .copied()
                .or_else(|| CommandId::from_action_name(name))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mru_reorders_dedupes_and_caps() {
        let (a, b, c, d) = (
            CommandId::NewTerminalTab,
            CommandId::SplitRight,
            CommandId::GoToSymbol,
            CommandId::Find,
        );
        let mut recent = Vec::new();
        for id in [a, b, c] {
            mru_push(&mut recent, id, 3);
        }
        assert_eq!(recent, vec![c, b, a]);
        // Re-running an older entry moves it to the top without duplicating.
        mru_push(&mut recent, a, 3);
        assert_eq!(recent, vec![a, c, b]);
        // A new entry evicts the oldest once the cap is reached.
        mru_push(&mut recent, d, 3);
        assert_eq!(recent, vec![d, a, c]);
        // The cap also shrinks an over-long list.
        mru_push(&mut recent, d, 1);
        assert_eq!(recent, vec![d]);
    }

    #[test]
    fn recents_persist_in_order_and_owner_ids_resolve() {
        const OWNED: CommandId = CommandId::new("example::Owned");
        let dir = std::env::temp_dir().join(format!("lb-recent-{}", std::process::id()));
        let file = dir.join("command-palette-recent.json");
        // `save_names` creates the directory itself.
        save_names(
            &file,
            &[OWNED.action_name(), "tab::NewTerminal", "gone::Removed"],
        )
        .unwrap();
        let names = load_names(&file);
        let lookup = std::collections::HashMap::from([(OWNED.action_name(), OWNED)]);
        assert_eq!(
            resolve(&names, &lookup),
            vec![OWNED, CommandId::NewTerminalTab]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_names_in_recents_resolve_to_the_new_ids() {
        let names = [
            "editor.add-cursor",
            "zed::OpenKeymap",
            "connections::OpenHosts",
        ]
        .map(String::from);
        // Owner ids (`editor::*`) come from the live registry lookup.
        let lookup = std::collections::HashMap::from([(
            "editor::AddCursor",
            CommandId::new("editor::AddCursor"),
        )]);
        assert_eq!(
            resolve(&names, &lookup),
            vec![
                CommandId::new("editor::AddCursor"),
                CommandId::OpenKeymapJson,
                CommandId::OpenHosts
            ]
        );
    }

    #[test]
    fn missing_or_corrupt_file_is_empty() {
        assert!(load_names(Path::new("/nonexistent/recent.json")).is_empty());
        let file = std::env::temp_dir().join(format!("lb-recent-bad-{}.json", std::process::id()));
        std::fs::write(&file, "{not json").unwrap();
        assert!(load_names(&file).is_empty());
        let _ = std::fs::remove_file(&file);
    }
}
