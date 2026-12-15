// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Pure wire types of the persisted pane tree: a leaf is `{kind, state}` with
//! an opaque JSON `state`, so the session server can store and broadcast the
//! tree without understanding any leaf payload.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::pane::{PaneId, SplitAxis};

/// Wire tags of the leaf kinds this build writes. The tree keeps `kind` as a
/// string so leaves of other builds survive a round trip.
pub mod leaf_kind {
    pub const TERMINAL: &str = "terminal";
    pub const EDITOR: &str = "editor";
    pub const SFTP: &str = "sftp";
}

/// A persisted leaf: a kind tag plus that kind's state, kept untyped on the
/// wire (see the module docs).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SerializedPane {
    pub kind: String,
    #[serde(default)]
    pub state: Value,
    /// Pane label, if the user set one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// A node of the persisted pane tree. Unknown node types deserialize to
/// [`SerializedNode::Unknown`] and are dropped at restore.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum SerializedNode {
    /// A leaf. `id` is only meaningful within this file (ids are re-minted at
    /// restore); it keys the `active` leaf.
    Pane {
        id: PaneId,
        #[serde(flatten)]
        pane: SerializedPane,
    },
    /// An n-ary split sized by `flexes`.
    Axis {
        #[serde(default)]
        id: PaneId,
        axis: SplitAxis,
        members: Vec<SerializedNode>,
        #[serde(default)]
        flexes: Vec<f32>,
    },
    #[serde(other)]
    Unknown,
}

/// A persisted pane tree plus the active leaf (by file-local id).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SerializedTree {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root: Option<SerializedNode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active: Option<PaneId>,
}

/// One persisted tab: a pane group.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PaneGroupSnapshot {
    /// User rename (`custom_title`), if set.
    #[serde(default)]
    pub title: Option<String>,
    /// The tab sits in its Space's pinned group.
    #[serde(default)]
    pub pinned: bool,
    pub tree: SerializedTree,
}

impl SerializedTree {
    /// Attach each leaf's label (by file-local pane id).
    pub fn set_labels(&mut self, label_of: impl Fn(PaneId) -> Option<String>) {
        fn walk(node: &mut SerializedNode, label_of: &impl Fn(PaneId) -> Option<String>) {
            match node {
                SerializedNode::Pane { id, pane } => pane.label = label_of(*id),
                SerializedNode::Axis { members, .. } => {
                    members.iter_mut().for_each(|m| walk(m, label_of))
                }
                SerializedNode::Unknown => {}
            }
        }
        if let Some(root) = &mut self.root {
            walk(root, &label_of);
        }
    }

    /// Number of leaves.
    pub fn leaf_count(&self) -> usize {
        self.root.as_ref().map_or(0, count_leaves)
    }
}

/// Scrollback keys of the terminal leaves of `tree`, sorted and unique.
pub fn scrollback_keys(tree: &SerializedTree) -> Vec<String> {
    fn walk(node: &SerializedNode, keys: &mut Vec<String>) {
        match node {
            SerializedNode::Pane { pane, .. } if pane.kind == leaf_kind::TERMINAL => {
                if let Some(key) = pane.state.get("scrollbackId").and_then(Value::as_str) {
                    keys.push(key.to_string());
                }
            }
            SerializedNode::Axis { members, .. } => members.iter().for_each(|m| walk(m, keys)),
            SerializedNode::Pane { .. } | SerializedNode::Unknown => {}
        }
    }
    let mut keys = Vec::new();
    if let Some(root) = &tree.root {
        walk(root, &mut keys);
    }
    keys.sort();
    keys.dedup();
    keys
}

/// The flexes of the members selected by `keep`, renormalised to sum 1.0.
/// Malformed input (wrong length, non-finite / non-positive values) yields an
/// even split of the survivors.
pub fn surviving_flexes(flexes: &[f32], keep: &[bool]) -> Vec<f32> {
    let n_keep = keep.iter().filter(|k| **k).count();
    let well_formed =
        flexes.len() == keep.len() && flexes.iter().all(|f| f.is_finite() && *f > 0.0);
    let picked: Vec<f32> = if well_formed {
        flexes
            .iter()
            .zip(keep)
            .filter(|(_, k)| **k)
            .map(|(f, _)| *f)
            .collect()
    } else {
        Vec::new()
    };
    let sum: f32 = picked.iter().sum();
    if picked.len() == n_keep && sum.is_finite() && sum > 0.0 {
        picked.into_iter().map(|f| f / sum).collect()
    } else if n_keep == 0 {
        Vec::new()
    } else {
        vec![1.0 / n_keep as f32; n_keep]
    }
}

fn count_leaves(n: &SerializedNode) -> usize {
    match n {
        SerializedNode::Pane { .. } => 1,
        SerializedNode::Axis { members, .. } => members.iter().map(count_leaves).sum(),
        SerializedNode::Unknown => 0,
    }
}

pub fn node_has_leaf(n: &SerializedNode, target: PaneId) -> bool {
    match n {
        SerializedNode::Pane { id, .. } => *id == target,
        SerializedNode::Axis { members, .. } => members.iter().any(|m| node_has_leaf(m, target)),
        SerializedNode::Unknown => false,
    }
}

pub fn first_leaf_id(n: &SerializedNode) -> Option<PaneId> {
    match n {
        SerializedNode::Pane { id, .. } => Some(*id),
        SerializedNode::Axis { members, .. } => members.iter().find_map(first_leaf_id),
        SerializedNode::Unknown => None,
    }
}

/// Who owns a leaf's live state (ADR 0007 decision 2).
///
/// Server leaves have live state in the session server (terminals, SFTP);
/// client leaves are opaque payloads the server stores but never interprets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeafClass {
    Server,
    Client,
}

/// Classify a leaf by its wire `kind`. Unknown kinds are [`LeafClass::Client`].
pub fn leaf_class(kind: &str) -> LeafClass {
    match kind {
        leaf_kind::TERMINAL | leaf_kind::SFTP => LeafClass::Server,
        _ => LeafClass::Client,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leaf_classes() {
        assert_eq!(leaf_class("terminal"), LeafClass::Server);
        assert_eq!(leaf_class("sftp"), LeafClass::Server);
        assert_eq!(leaf_class("editor"), LeafClass::Client);
        assert_eq!(leaf_class("from-the-future"), LeafClass::Client);
    }
}
