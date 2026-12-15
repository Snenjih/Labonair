// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! How a client follows a stored pane tree (ADR 0007).
//!
//! The ids inside a stored tab payload (`SerializedNode` leaf and axis ids)
//! are the identity every client shares: the server keeps them and mints new
//! ones as `max + 1`. [`crate::pane::PaneId`] values of a running client are a
//! per-process counter, so each client keeps a per-tab [`PaneIdMap`] between
//! the two. Pane intents are sent with payload ids; a pushed tree is compared
//! with the one the client last followed ([`diff_trees`]) so only the leaves
//! that really changed get or lose a view.

use crate::snapshot::leaf_kind;
use std::collections::HashMap;

use serde_json::Value;

use crate::pane::{PaneId, SplitAxis};
use crate::pane_group::{Member, PaneGroup};
use crate::snapshot::{SerializedNode, SerializedPane, SerializedTree};
use crate::tree_intent::TreeIntent;

/// Payload id <-> runtime id of the leaves and axes of one tab. Leaves and
/// axes share one id space in a payload, as they do at runtime.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PaneIdMap {
    to_local: HashMap<u64, PaneId>,
    to_payload: HashMap<PaneId, u64>,
    /// The next payload id this client would mint: above every id it has seen.
    next: u64,
}

impl PaneIdMap {
    pub fn insert(&mut self, payload: u64, local: PaneId) {
        if let Some(old) = self.to_local.insert(payload, local) {
            self.to_payload.remove(&old);
        }
        if let Some(old) = self.to_payload.insert(local, payload) {
            if old != payload {
                self.to_local.remove(&old);
            }
        }
        self.next = self.next.max(payload.saturating_add(1));
    }

    pub fn local(&self, payload: u64) -> Option<PaneId> {
        self.to_local.get(&payload).copied()
    }

    pub fn payload(&self, local: PaneId) -> Option<u64> {
        self.to_payload.get(&local).copied()
    }

    pub fn remove_local(&mut self, local: PaneId) {
        if let Some(payload) = self.to_payload.remove(&local) {
            self.to_local.remove(&payload);
        }
    }

    pub fn remove_payload(&mut self, payload: u64) {
        if let Some(local) = self.to_local.remove(&payload) {
            self.to_payload.remove(&local);
        }
    }

    /// Keep only the entries whose payload id satisfies `keep`.
    pub fn retain_payloads(&mut self, keep: impl Fn(u64) -> bool) {
        self.to_local.retain(|payload, _| keep(*payload));
        let live = &self.to_local;
        self.to_payload
            .retain(|_, payload| live.contains_key(payload));
    }

    /// Keep only the entries whose runtime id satisfies `keep`.
    pub fn retain_locals(&mut self, keep: impl Fn(PaneId) -> bool) {
        self.to_payload.retain(|local, _| keep(*local));
        let live = &self.to_payload;
        self.to_local.retain(|_, local| live.contains_key(local));
    }

    /// The payload id of `local`, minted as `max + 1` when it has none yet.
    pub fn payload_or_mint(&mut self, local: PaneId) -> u64 {
        if let Some(payload) = self.payload(local) {
            return payload;
        }
        let payload = self.next.max(1);
        self.insert(payload, local);
        payload
    }

    /// Account for the ids of `tree` so a minted id never reuses one it holds.
    pub fn note_tree(&mut self, tree: &SerializedTree) {
        let mut ids = Vec::new();
        if let Some(root) = &tree.root {
            collect_ids(root, &mut ids);
        }
        if let Some(max) = ids.into_iter().max() {
            self.next = self.next.max(max.saturating_add(1));
        }
    }

    pub fn is_empty(&self) -> bool {
        self.to_local.is_empty()
    }
}

fn collect_ids(node: &SerializedNode, out: &mut Vec<u64>) {
    match node {
        SerializedNode::Pane { id, .. } => out.push(*id),
        SerializedNode::Axis { id, members, .. } => {
            out.push(*id);
            members.iter().for_each(|m| collect_ids(m, out));
        }
        SerializedNode::Unknown => {}
    }
}

/// The leaf with payload id `id`.
pub fn leaf_of(tree: &SerializedTree, id: u64) -> Option<&SerializedPane> {
    let mut all = HashMap::new();
    leaves(tree.root.as_ref()?, &mut all);
    all.get(&id).copied()
}

/// Every id (leaves and axes) of `tree`.
pub fn tree_ids(tree: &SerializedTree) -> Vec<u64> {
    let mut ids = Vec::new();
    if let Some(root) = &tree.root {
        collect_ids(root, &mut ids);
    }
    ids
}

/// Give every leaf of `captured` that `stored` has too (same kind) the
/// stored state: what a window captures of its tabs then differs from the
/// server's copy by structure only. Leaf states travel as their own intents
/// ([`LeafObserver`]).
pub fn keep_stored_states(captured: &mut SerializedTree, stored: &SerializedTree) {
    fn walk(node: &mut SerializedNode, stored: &HashMap<u64, &SerializedPane>) {
        match node {
            SerializedNode::Pane { id, pane } => {
                if let Some(old) = stored.get(id).filter(|old| old.kind == pane.kind) {
                    pane.state = old.state.clone();
                }
            }
            SerializedNode::Axis { members, .. } => {
                members.iter_mut().for_each(|m| walk(m, stored))
            }
            SerializedNode::Unknown => {}
        }
    }
    let mut leaves_of = HashMap::new();
    if let Some(root) = &stored.root {
        leaves(root, &mut leaves_of);
    }
    if let Some(root) = &mut captured.root {
        walk(root, &leaves_of);
    }
}

/// The last state this window saw of each of its leaves. A leaf state goes to
/// the server when the leaf *changed here*, never merely because the stored
/// copy differs: two windows showing one leaf (each with its own cursor) must
/// not overwrite each other's state forever.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LeafObserver(HashMap<u64, Value>);

impl LeafObserver {
    /// Record `live` as the state of leaf `id`; `true` when the leaf was
    /// seen before with another state. The first sighting only records.
    pub fn changed(&mut self, id: u64, live: &Value) -> bool {
        match self.0.insert(id, live.clone()) {
            Some(before) => before != *live,
            None => false,
        }
    }

    /// Forget the leaves `keep` rejects (their panes are gone).
    pub fn retain(&mut self, keep: impl Fn(u64) -> bool) {
        self.0.retain(|id, _| keep(*id));
    }
}

/// The payload id of `local` when the tree the client follows (what the
/// server has stored) holds it: only such a pane can be named in an intent.
pub fn stored_id(map: &PaneIdMap, followed: &SerializedTree, local: PaneId) -> Option<u64> {
    let payload = map.payload(local)?;
    tree_ids(followed).contains(&payload).then_some(payload)
}

fn axis_flexes(node: &SerializedNode, id: u64) -> Option<&Vec<f32>> {
    match node {
        SerializedNode::Axis {
            id: axis,
            flexes,
            members,
            ..
        } => {
            if *axis == id {
                return Some(flexes);
            }
            members.iter().find_map(|m| axis_flexes(m, id))
        }
        _ => None,
    }
}

/// The resize intents that turn the stored sizes (`followed`) into the sizes
/// of `group`, which the user dragged or nudged locally: one per boundary
/// whose position within its axis differs, named by stored ids. Axes the
/// server does not store (or stores with other members) are left out.
pub fn resize_intents(
    group: &PaneGroup,
    map: &PaneIdMap,
    followed: &SerializedTree,
) -> Vec<TreeIntent> {
    fn walk(
        member: &Member,
        map: &PaneIdMap,
        followed: &SerializedTree,
        out: &mut Vec<TreeIntent>,
    ) {
        let Member::Axis(axis) = member else { return };
        if let Some(stored) = stored_id(map, followed, axis.id)
            .and_then(|id| Some((id, axis_flexes(followed.root.as_ref()?, id)?)))
            .filter(|(_, flexes)| flexes.len() == axis.flexes.len())
        {
            let (id, stored) = stored;
            for boundary in 0..axis.flexes.len().saturating_sub(1) {
                let position = |flexes: &[f32]| flexes[..=boundary].iter().sum::<f32>();
                let fraction = position(&axis.flexes);
                if (fraction - position(stored)).abs() > 1e-3 {
                    out.push(TreeIntent::ResizeSplit {
                        axis: id,
                        boundary,
                        fraction,
                    });
                }
            }
        }
        for child in &axis.members {
            walk(child, map, followed, out);
        }
    }
    let mut out = Vec::new();
    if let Some(root) = &group.root {
        walk(root, map, followed, &mut out);
    }
    out
}

/// Translate a tree with runtime ids into one with payload ids, minting
/// payload ids for leaves and axes that have none.
pub fn to_payload_tree(tree: &SerializedTree, map: &mut PaneIdMap) -> SerializedTree {
    fn node(n: &SerializedNode, map: &mut PaneIdMap) -> SerializedNode {
        match n {
            SerializedNode::Pane { id, pane } => SerializedNode::Pane {
                id: map.payload_or_mint(*id),
                pane: pane.clone(),
            },
            SerializedNode::Axis {
                id,
                axis,
                members,
                flexes,
            } => SerializedNode::Axis {
                id: map.payload_or_mint(*id),
                axis: *axis,
                members: members.iter().map(|m| node(m, map)).collect(),
                flexes: flexes.clone(),
            },
            SerializedNode::Unknown => SerializedNode::Unknown,
        }
    }
    SerializedTree {
        root: tree.root.as_ref().map(|r| node(r, map)),
        active: None,
    }
}

/// The shape of a tree without its leaf payloads.
#[derive(Debug, Clone, PartialEq)]
enum Skeleton {
    Leaf(u64),
    Axis(u64, SplitAxis, Vec<f32>, Vec<Skeleton>),
    Unknown,
}

fn skeleton(n: &SerializedNode) -> Skeleton {
    match n {
        SerializedNode::Pane { id, .. } => Skeleton::Leaf(*id),
        SerializedNode::Axis {
            id,
            axis,
            members,
            flexes,
        } => Skeleton::Axis(
            *id,
            *axis,
            flexes.clone(),
            members.iter().map(skeleton).collect(),
        ),
        SerializedNode::Unknown => Skeleton::Unknown,
    }
}

fn leaves<'a>(n: &'a SerializedNode, out: &mut HashMap<u64, &'a SerializedPane>) {
    match n {
        SerializedNode::Pane { id, pane } => {
            out.insert(*id, pane);
        }
        SerializedNode::Axis { members, .. } => members.iter().for_each(|m| leaves(m, out)),
        SerializedNode::Unknown => {}
    }
}

/// What differs between the tree a client follows and a pushed one, by
/// payload id. Lists are in visual order of the tree they come from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TreeDiff {
    /// Leaves only the new tree has: they need a view.
    pub added: Vec<u64>,
    /// Leaves only the old tree had: their view goes.
    pub removed: Vec<u64>,
    /// Leaves both trees have and whose kind, state or label differ. Whether
    /// that is more than the view already shows is the caller's call
    /// ([`same_identity`]).
    pub changed: Vec<u64>,
    /// Axes, order or sizes differ (a resize, a move, a split...).
    pub structure_changed: bool,
}

impl TreeDiff {
    pub fn is_empty(&self) -> bool {
        self.added.is_empty()
            && self.removed.is_empty()
            && self.changed.is_empty()
            && !self.structure_changed
    }
}

/// Compare two trees by payload id. `active` is per-client view state and
/// never counts.
pub fn diff_trees(old: &SerializedTree, new: &SerializedTree) -> TreeDiff {
    let (mut old_leaves, mut new_leaves) = (HashMap::new(), HashMap::new());
    if let Some(root) = &old.root {
        leaves(root, &mut old_leaves);
    }
    if let Some(root) = &new.root {
        leaves(root, &mut new_leaves);
    }
    let order = |tree: &SerializedTree| {
        let mut ids = Vec::new();
        if let Some(root) = &tree.root {
            collect_ids(root, &mut ids);
        }
        ids
    };
    let mut diff = TreeDiff::default();
    for id in order(old) {
        if old_leaves.contains_key(&id) && !new_leaves.contains_key(&id) {
            diff.removed.push(id);
        }
    }
    for id in order(new) {
        match (old_leaves.get(&id), new_leaves.get(&id)) {
            (None, Some(_)) => diff.added.push(id),
            (Some(a), Some(b)) if a != b => diff.changed.push(id),
            _ => {}
        }
    }
    diff.structure_changed = old.root.as_ref().map(skeleton) != new.root.as_ref().map(skeleton);
    diff
}

/// The entries of `map` whose view can stay when the tab moves from the tree
/// it `followed` to the `pushed` one: ids the followed tree had (a pane only
/// this client created is not stored yet and goes), whose pane is still
/// `alive` in the tab, and whose view still shows what `pushed` says
/// (`view_differs(payload, pane, pushed leaf)` is `false`). Everything else is
/// created or retired by the caller.
pub fn followable_map(
    map: &PaneIdMap,
    followed: &SerializedTree,
    pushed: &SerializedTree,
    alive: impl Fn(PaneId) -> bool,
    view_differs: impl Fn(PaneId, &SerializedPane) -> bool,
) -> PaneIdMap {
    let followed_ids: std::collections::HashSet<u64> = tree_ids(followed).into_iter().collect();
    let mut known = map.clone();
    known.retain_payloads(|payload| followed_ids.contains(&payload));
    known.retain_locals(alive);
    for payload in diff_trees(followed, pushed).changed {
        let (Some(local), Some(leaf)) = (known.local(payload), leaf_of(pushed, payload)) else {
            continue;
        };
        if view_differs(local, leaf) {
            known.remove_payload(payload);
        }
    }
    known
}

/// Whether two leaves are the same thing to look at: what a view is built
/// from stays equal (the terminal's session, the editor's file, the SFTP
/// host), while volatile state (cwd, cursor, scrollback position) may differ.
/// A leaf of any other kind is the same only when its state is.
pub fn same_identity(a: &SerializedPane, b: &SerializedPane) -> bool {
    if a.kind != b.kind {
        return false;
    }
    let key =
        |pane: &SerializedPane, name: &str| -> Option<Value> { pane.state.get(name).cloned() };
    match a.kind.as_str() {
        leaf_kind::TERMINAL => key(a, "scrollbackId") == key(b, "scrollbackId"),
        leaf_kind::EDITOR => key(a, "path") == key(b, "path"),
        leaf_kind::SFTP => key(a, "hostId") == key(b, "hostId"),
        _ => a.state == b.state,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn leaf(id: u64, kind: &str, state: Value) -> SerializedNode {
        SerializedNode::Pane {
            id,
            pane: SerializedPane {
                kind: kind.into(),
                state,
                label: None,
            },
        }
    }

    fn axis(id: u64, members: Vec<SerializedNode>, flexes: Vec<f32>) -> SerializedNode {
        SerializedNode::Axis {
            id,
            axis: SplitAxis::Horizontal,
            members,
            flexes,
        }
    }

    fn tree(root: SerializedNode) -> SerializedTree {
        SerializedTree {
            root: Some(root),
            active: None,
        }
    }

    fn pair() -> SerializedTree {
        tree(axis(
            3,
            vec![
                leaf(1, "editor", json!({"path": "/a"})),
                leaf(2, "terminal", json!({})),
            ],
            vec![0.5, 0.5],
        ))
    }

    #[test]
    fn map_mints_above_every_id_it_has_seen() {
        let mut map = PaneIdMap::default();
        map.note_tree(&pair());
        map.insert(1, 100);
        assert_eq!(map.local(1), Some(100));
        assert_eq!(map.payload(100), Some(1));
        assert_eq!(map.payload_or_mint(100), 1);
        assert_eq!(map.payload_or_mint(200), 4);
        assert_eq!(map.payload_or_mint(201), 5);
        assert_eq!(map.local(4), Some(200));
        map.remove_local(200);
        assert_eq!(map.local(4), None);
        assert_eq!(map.payload_or_mint(202), 6);
        map.retain_payloads(|p| p == 1);
        assert_eq!((map.local(5), map.payload(201)), (None, None));
        assert_eq!(map.local(1), Some(100));
    }

    #[test]
    fn rebinding_either_side_drops_the_stale_entry() {
        let mut map = PaneIdMap::default();
        map.insert(1, 10);
        map.insert(1, 11);
        assert_eq!(
            (map.local(1), map.payload(10), map.payload(11)),
            (Some(11), None, Some(1))
        );
        map.insert(2, 11);
        assert_eq!((map.local(1), map.local(2)), (None, Some(11)));
    }

    #[test]
    fn local_trees_translate_to_payload_ids_and_back_stay_stable() {
        let local = tree(axis(
            900,
            vec![leaf(10, "editor", json!(1)), leaf(11, "terminal", json!(2))],
            vec![0.4, 0.6],
        ));
        let mut map = PaneIdMap::default();
        map.insert(7, 10);
        let payload = to_payload_tree(&local, &mut map);
        let SerializedNode::Axis { id, members, .. } = payload.root.clone().unwrap() else {
            panic!("axis")
        };
        assert_eq!(crate::snapshot::first_leaf_id(&members[0]), Some(7));
        assert_eq!(id, 8);
        assert_eq!(crate::snapshot::first_leaf_id(&members[1]), Some(9));
        assert_eq!(payload.active, None);
        assert_eq!(to_payload_tree(&local, &mut map), payload);
    }

    #[test]
    fn only_stored_panes_can_be_named_in_an_intent() {
        let mut map = PaneIdMap::default();
        map.insert(1, 10);
        map.insert(3, 12);
        map.insert(9, 13);
        let stored = pair();
        assert_eq!(stored_id(&map, &stored, 10), Some(1));
        assert_eq!(stored_id(&map, &stored, 12), Some(3));
        assert_eq!(stored_id(&map, &stored, 13), None);
        assert_eq!(stored_id(&map, &stored, 99), None);
    }

    #[test]
    fn local_size_changes_become_resize_intents_by_stored_id() {
        use crate::pane_group::PaneAxis;
        let mut map = PaneIdMap::default();
        map.insert(3, 30);
        map.insert(1, 10);
        map.insert(2, 11);
        let local = |flexes: Vec<f32>| PaneGroup {
            root: Some(Member::Axis(PaneAxis::with_flexes(
                30,
                SplitAxis::Horizontal,
                vec![Member::Pane(10), Member::Pane(11)],
                flexes,
            ))),
        };
        let stored = pair();
        assert!(resize_intents(&local(vec![0.5, 0.5]), &map, &stored).is_empty());
        assert_eq!(
            resize_intents(&local(vec![0.25, 0.75]), &map, &stored),
            vec![TreeIntent::ResizeSplit {
                axis: 3,
                boundary: 0,
                fraction: 0.25
            }]
        );
        let mut unknown = PaneIdMap::default();
        unknown.insert(1, 10);
        assert!(resize_intents(&local(vec![0.25, 0.75]), &unknown, &stored).is_empty());
    }

    #[test]
    fn captured_trees_carry_the_stored_state_of_leaves_the_server_has() {
        let stored = pair();
        let mut captured = tree(axis(
            3,
            vec![
                leaf(1, "editor", json!({"path": "/a", "state": {"line": 99}})),
                leaf(7, "terminal", json!({"cwd": "/new"})),
            ],
            vec![0.5, 0.5],
        ));
        keep_stored_states(&mut captured, &stored);
        let state = |t: &SerializedTree, id| leaf_of(t, id).map(|l| l.state.clone());
        assert_eq!(state(&captured, 1), Some(json!({"path": "/a"})));
        assert_eq!(state(&captured, 7), Some(json!({"cwd": "/new"})));
        let mut swapped = tree(axis(
            3,
            vec![
                leaf(1, "terminal", json!({"cwd": "/x"})),
                leaf(2, "terminal", json!({})),
            ],
            vec![0.5, 0.5],
        ));
        keep_stored_states(&mut swapped, &stored);
        assert_eq!(state(&swapped, 1), Some(json!({"cwd": "/x"})));
    }

    #[test]
    fn a_leaf_state_is_sent_when_it_changed_here_not_when_the_copy_differs() {
        let mut seen = LeafObserver::default();
        assert!(!seen.changed(1, &json!({"line": 1})));
        assert!(!seen.changed(1, &json!({"line": 1})));
        assert!(seen.changed(1, &json!({"line": 2})));
        assert!(!seen.changed(1, &json!({"line": 2})));
        seen.retain(|id| id != 1);
        assert!(!seen.changed(1, &json!({"line": 9})));
    }

    #[test]
    fn identical_trees_have_an_empty_diff_whatever_the_active_pane() {
        let mut other = pair();
        other.active = Some(2);
        assert!(diff_trees(&pair(), &other).is_empty());
    }

    #[test]
    fn a_split_adds_a_leaf_and_a_close_removes_one() {
        let split = tree(axis(
            3,
            vec![
                leaf(1, "editor", json!({"path": "/a"})),
                leaf(2, "terminal", json!({})),
                leaf(5, "terminal", json!({})),
            ],
            vec![0.3, 0.3, 0.4],
        ));
        let diff = diff_trees(&pair(), &split);
        assert_eq!(diff.added, vec![5]);
        assert!(diff.removed.is_empty() && diff.changed.is_empty());
        assert!(diff.structure_changed);
        let back = diff_trees(&split, &pair());
        assert_eq!(back.removed, vec![5]);
        assert!(back.added.is_empty());
    }

    #[test]
    fn a_resize_changes_the_structure_but_no_leaf() {
        let mut resized = pair();
        let Some(SerializedNode::Axis { flexes, .. }) = &mut resized.root else {
            panic!("axis")
        };
        *flexes = vec![0.2, 0.8];
        let diff = diff_trees(&pair(), &resized);
        assert_eq!(
            diff,
            TreeDiff {
                structure_changed: true,
                ..TreeDiff::default()
            }
        );
    }

    #[test]
    fn a_swap_is_a_structure_change_and_a_new_state_is_a_changed_leaf() {
        let swapped = tree(axis(
            3,
            vec![
                leaf(2, "terminal", json!({})),
                leaf(1, "editor", json!({"path": "/b"})),
            ],
            vec![0.5, 0.5],
        ));
        let diff = diff_trees(&pair(), &swapped);
        assert!(diff.structure_changed);
        assert_eq!(diff.changed, vec![1]);
        assert!(diff.added.is_empty() && diff.removed.is_empty());
    }

    #[test]
    fn a_follow_keeps_views_only_of_unchanged_stored_leaves() {
        let followed = pair();
        let mut map = PaneIdMap::default();
        map.insert(1, 10);
        map.insert(2, 11);
        map.insert(3, 12);
        map.insert(4, 13);
        let pushed = tree(axis(
            3,
            vec![
                leaf(1, "editor", json!({"path": "/b"})),
                leaf(2, "terminal", json!({"cwd": "/elsewhere"})),
                leaf(5, "terminal", json!({})),
            ],
            vec![0.3, 0.3, 0.4],
        ));
        let known = followable_map(
            &map,
            &followed,
            &pushed,
            |local| local != 11,
            |_, leaf| leaf.kind == "editor",
        );
        assert_eq!(known.local(1), None);
        assert_eq!(known.local(2), None);
        assert_eq!(known.local(4), None);
        assert_eq!(known.local(3), Some(12));
        let keep_all = followable_map(&map, &followed, &followed, |_| true, |_, _| true);
        assert_eq!(
            [
                keep_all.local(1),
                keep_all.local(2),
                keep_all.local(3),
                keep_all.local(4)
            ],
            [Some(10), Some(11), Some(12), None]
        );
    }

    #[test]
    fn identity_ignores_volatile_state_only() {
        let editor = |state: Value| SerializedPane {
            kind: "editor".into(),
            state,
            label: None,
        };
        assert!(same_identity(
            &editor(json!({"path": "/a", "state": {"line": 1}})),
            &editor(json!({"path": "/a", "state": {"line": 90}}))
        ));
        assert!(!same_identity(
            &editor(json!({"path": "/a"})),
            &editor(json!({"path": "/b"}))
        ));
        let terminal = |cwd: &str, key: &str| SerializedPane {
            kind: "terminal".into(),
            state: json!({"cwd": cwd, "scrollbackId": key}),
            label: None,
        };
        assert!(same_identity(&terminal("/x", "k"), &terminal("/y", "k")));
        assert!(!same_identity(
            &terminal("/x", "k"),
            &terminal("/x", "other")
        ));
        assert!(!same_identity(
            &terminal("/x", "k"),
            &editor(json!({"path": "/a"}))
        ));
    }
}
