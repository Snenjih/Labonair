// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The stored tab payload of the multi-process Workspace store.
//!
//! A stored tab's payload is the pane group itself ([`PaneGroupSnapshot`]):
//! title, pin state and the pane tree. The ids inside the tree (leaves and
//! axes) are the identity all clients share; each client keeps a per-tab
//! [`labonair_layout::tree_sync::PaneIdMap`] between them and its own runtime
//! pane ids. The focused pane stays local: a stored tree has no `active`.

use crate::session_v3::{
    PaneGroupSnapshot, PaneSessionKind, PaneState, SerializedNode, SerializedPane,
};
use labonair_workspace_storage::StoredTab;

/// The pane group a stored tab holds, `None` when the payload is not one.
pub(crate) fn tab_group(stored: &StoredTab) -> Option<PaneGroupSnapshot> {
    serde_json::from_value(stored.payload.clone()).ok()
}

/// The stored form of a pane group, with the scrollback keys it references.
pub(crate) fn stored_tab(
    id: labonair_workspace_storage::TabId,
    group: &PaneGroupSnapshot,
) -> Option<StoredTab> {
    Some(StoredTab {
        id,
        payload: serde_json::to_value(group).ok()?,
        scrollback_keys: labonair_layout::snapshot::scrollback_keys(&group.tree),
    })
}

/// Label and kind of a saved tab without restoring it (for Spaces this window
/// has not joined). `None` for a record with no readable pane.
pub(crate) fn parked_tab(stored: &StoredTab) -> Option<crate::spaces::ParkedTab> {
    fn first_pane(node: &SerializedNode) -> Option<(&SerializedPane, PaneState)> {
        match node {
            SerializedNode::Pane { pane, .. } => Some((pane, crate::session_v3::parse_pane(pane)?)),
            SerializedNode::Axis { members, .. } => members.iter().find_map(first_pane),
            SerializedNode::Unknown => None,
        }
    }
    fn file_name(path: &str) -> Option<String> {
        let name = std::path::Path::new(path).file_name()?;
        Some(name.to_string_lossy().into_owned())
    }
    let group = tab_group(stored)?;
    let (pane, state) = first_pane(group.tree.root.as_ref()?)?;
    let kind = state.kind();
    let (derived, ssh) = match &state {
        PaneState::Terminal(t) => (
            t.cwd.as_deref().and_then(file_name),
            t.kind == PaneSessionKind::Ssh,
        ),
        PaneState::Editor(e) => (file_name(&e.path), false),
        PaneState::Sftp(s) => (s.title.clone(), false),
    };
    Some(crate::spaces::ParkedTab {
        shared_id: stored.id,
        kind,
        ssh,
        label: group
            .title
            .clone()
            .or_else(|| pane.label.clone())
            .or(derived)
            .unwrap_or_else(|| kind.default_title().to_string()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session_v3::SerializedTree;

    fn group() -> PaneGroupSnapshot {
        PaneGroupSnapshot {
            title: Some("Shells".into()),
            pinned: true,
            tree: SerializedTree {
                root: Some(SerializedNode::Pane {
                    id: 3,
                    pane: SerializedPane {
                        label: Some("logs".into()),
                        kind: labonair_layout::snapshot::leaf_kind::TERMINAL.into(),
                        state: serde_json::json!({
                            "kind": "local",
                            "scrollbackId": "scrollback-a"
                        }),
                    },
                }),
                active: None,
            },
        }
    }

    #[test]
    fn a_stored_tab_is_the_pane_group_and_lists_its_scrollback() {
        let id = labonair_workspace_storage::TabId::new();
        let stored = stored_tab(id, &group()).expect("encode");
        assert_eq!(stored.scrollback_keys, vec!["scrollback-a"]);
        assert_eq!(tab_group(&stored), Some(group()));
        assert_eq!(stored.payload["title"], "Shells");
        assert_eq!(stored.payload["pinned"], true);
        assert_eq!(
            parked_tab(&stored).map(|tab| tab.label),
            Some("Shells".into())
        );
    }

    #[test]
    fn a_payload_that_is_not_a_pane_group_has_no_group() {
        let stored = StoredTab {
            id: labonair_workspace_storage::TabId::new(),
            payload: serde_json::json!({"version": 1, "tree": {"root": {
                "type": "pane", "id": "a-uuid", "kind": "terminal", "state": {}
            }}}),
            scrollback_keys: Vec::new(),
        };
        assert_eq!(tab_group(&stored), None);
        assert!(parked_tab(&stored).is_none());
    }
}
