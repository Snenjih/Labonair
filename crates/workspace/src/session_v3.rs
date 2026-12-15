// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Session snapshot format v3: every tab is a pane group whose leaves are
//! `{kind, state}` (ADR 0002).
//!
//! This is a self-contained, pure data module; the GPUI-side capture and
//! restore wiring lives in [`crate::session_io`].
//!
//! * **Wire types** — [`SessionSnapshotV3`] / [`SpacesSnapshotV3`] are the
//!   envelopes; a tab is a [`PaneGroupSnapshot`] (title + a
//!   [`SerializedTree`]) and a leaf is a [`SerializedPane`] (`kind` string +
//!   opaque `state` JSON). The leaf payload is deliberately untyped on the wire
//!   so an unknown kind, or a kind this build cannot read, never makes the
//!   whole record unreadable; it is simply dropped at restore.
//! * **Typed payload** — [`PaneState`] is what the workspace actually works
//!   with; [`SerializedPane::parse`] / [`PaneState::to_wire`] convert.
//!   Transient kinds (git graph, diffs, hosts, AI diff) have no
//!   `PaneState` and are not persisted.
//! * **Restore** — [`restore_tree`] rebuilds a [`WorkspaceLayout`] with fresh
//!   pane ids, dropping unknown / invalid leaves and collapsing the tree.
//!   [`SerializedTree::capture`] is the inverse used when saving.

use labonair_layout::snapshot::leaf_kind;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::context::WorkspaceIdentity;
use crate::pane::{PaneId, WorkspaceLayout};
use crate::pane_group::{Member, PaneAxis, PaneGroup};
use crate::pane_kind::PaneKind;
pub use labonair_layout::snapshot::{
    first_leaf_id, node_has_leaf, surviving_flexes, PaneGroupSnapshot, SerializedNode,
    SerializedPane, SerializedTree,
};
use labonair_layout::tree_sync::PaneIdMap;

/// Version stamp of the v3 format.
pub const SNAPSHOT_VERSION: u32 = 3;

/// Deepest tree [`restore_tree`] will follow. Real layouts nest a handful of
/// levels; this only bounds corrupt or hostile input.
pub const MAX_TREE_DEPTH: usize = 64;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PaneSessionSnapshot {
    pub kind: PaneSessionKind,
    /// Last known working directory (OSC 7) — the re-spawned shell starts here.
    pub cwd: Option<String>,
    /// Host id for an SSH pane.
    pub host_id: Option<String>,
    /// Stable UUID keying this pane's persisted scrollback file.
    /// `None` for panes with no captured scrollback.
    #[serde(default)]
    pub scrollback_id: Option<String>,
    /// Command that re-opens the pane's former foreground program (e.g.
    /// `claude --continue`), resolved at snapshot time. Whether it is offered
    /// or run is decided at restore time. Never set for SSH panes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_command: Option<String>,
    /// The detached session host's id for this pane's session (ADR 0006).
    /// Only meaningful with `host_kind == Detached`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_session_id: Option<u64>,
    /// Which host the session lived in. Absent means `app`.
    #[serde(default, skip_serializing_if = "HostKind::is_app")]
    pub host_kind: HostKind,
}

/// Who owned a terminal pane's session when the snapshot was taken.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HostKind {
    /// A PTY owned by the app process.
    #[default]
    App,
    /// A session of the detached session host daemon.
    Detached,
}

impl HostKind {
    fn is_app(&self) -> bool {
        *self == Self::App
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PaneSessionKind {
    Local,
    Ssh,
}

/// Result of a restore run — how many tabs came back and which were dropped.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RestoreResult {
    pub restored: usize,
    pub failed: Vec<(String, String)>,
}

// ─────────────────────────────── typed state ─────────────────────────────

/// Persisted state of an editor pane.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditorPaneState {
    pub path: String,
    /// Directory the editor was opened from (its pane anchor). Absent in
    /// older sessions; restore then falls back to the file's directory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// Editor-owned view/session payload (opaque to the workspace).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<labonair_editor::EditorSessionSnapshot>,
    /// The tab was showing its Preview content form.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub preview: bool,
}

/// Persisted state of an SFTP pane.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SftpPaneState {
    pub host_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

/// What a persisted leaf holds, per kind. The terminal payload is the v2
/// per-pane record unchanged (so scrollback ids stay addressable).
#[derive(Debug, Clone, PartialEq)]
pub enum PaneState {
    Terminal(PaneSessionSnapshot),
    Editor(EditorPaneState),
    Sftp(SftpPaneState),
}

impl PaneState {
    pub fn kind(&self) -> PaneKind {
        match self {
            PaneState::Terminal(_) => PaneKind::Terminal,
            PaneState::Editor(_) => PaneKind::Editor,
            PaneState::Sftp(_) => PaneKind::Sftp,
        }
    }

    /// Whether this state can be restored at all: required identifiers must be
    /// present and non-empty (a file path, a URL, a host id; an SSH terminal
    /// needs its host).
    pub fn is_valid(&self) -> bool {
        let non_empty = |s: &str| !s.trim().is_empty();
        match self {
            PaneState::Terminal(t) => {
                t.kind == PaneSessionKind::Local || t.host_id.as_deref().is_some_and(non_empty)
            }
            PaneState::Editor(e) => non_empty(&e.path),
            PaneState::Sftp(s) => non_empty(&s.host_id),
        }
    }

    /// The wire form of this state, `None` only if it cannot be encoded.
    pub fn to_wire(&self) -> Option<SerializedPane> {
        let (kind, state) = match self {
            PaneState::Terminal(t) => (leaf_kind::TERMINAL, serde_json::to_value(t)),
            PaneState::Editor(e) => (leaf_kind::EDITOR, serde_json::to_value(e)),
            PaneState::Sftp(s) => (leaf_kind::SFTP, serde_json::to_value(s)),
        };
        Some(SerializedPane {
            kind: kind.to_string(),
            state: state.ok()?,
            label: None,
        })
    }
}

// ───────────────────────────────── wire ──────────────────────────────────

/// Decode a wire leaf into a [`PaneState`]. `None` for an unknown kind, a
/// payload that does not match the kind, or a state that
/// [`PaneState::is_valid`] rejects.
pub fn parse_pane(pane: &SerializedPane) -> Option<PaneState> {
    let state = pane.state.clone();
    let parsed = match pane.kind.as_str() {
        leaf_kind::TERMINAL => PaneState::Terminal(serde_json::from_value(state).ok()?),
        leaf_kind::EDITOR => PaneState::Editor(serde_json::from_value(state).ok()?),
        leaf_kind::SFTP => PaneState::Sftp(serde_json::from_value(state).ok()?),
        _ => return None,
    };
    parsed.is_valid().then_some(parsed)
}

/// One workspace's persisted tabs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSnapshotV3 {
    pub version: u32,
    /// Unix seconds the snapshot was taken (diagnostics only).
    #[serde(default)]
    pub saved_at: u64,
    #[serde(default)]
    pub identity: WorkspaceIdentity,
    /// Index into `tabs` of the tab that was active.
    #[serde(default)]
    pub active_tab_index: usize,
    pub tabs: Vec<PaneGroupSnapshot>,
}

impl SessionSnapshotV3 {
    pub fn new(
        identity: WorkspaceIdentity,
        tabs: Vec<PaneGroupSnapshot>,
        active_tab_index: usize,
    ) -> Self {
        Self {
            version: SNAPSHOT_VERSION,
            saved_at: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0),
            identity,
            active_tab_index,
            tabs,
        }
    }
}

/// One persisted Space.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpaceEntryV3 {
    pub name: String,
    pub session: SessionSnapshotV3,
}

/// The persisted state of every Space.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpacesSnapshotV3 {
    pub version: u32,
    #[serde(default)]
    pub active_space_index: usize,
    pub spaces: Vec<SpaceEntryV3>,
}

impl SpacesSnapshotV3 {
    pub fn new(spaces: Vec<SpaceEntryV3>, active_space_index: usize) -> Self {
        Self {
            version: SNAPSHOT_VERSION,
            active_space_index,
            spaces,
        }
    }
}

// ────────────────────────────── flex helpers ─────────────────────────────

// ─────────────────────────────── capture ─────────────────────────────────

/// Capture a runtime layout. `state_of` supplies the persistable state of
/// each leaf; leaves it returns `None` for (transient kinds, panes that
/// cannot be saved) are left out and the tree collapses around them.
pub fn capture_tree(
    layout: &WorkspaceLayout,
    state_of: impl Fn(PaneId) -> Option<PaneState>,
) -> SerializedTree {
    let root = layout
        .group
        .root
        .as_ref()
        .and_then(|m| capture_member(m, &state_of));
    let active = layout
        .active
        .filter(|a| root.as_ref().is_some_and(|r| node_has_leaf(r, *a)))
        .or_else(|| root.as_ref().and_then(first_leaf_id));
    SerializedTree { root, active }
}

fn capture_member(
    m: &Member,
    state_of: &impl Fn(PaneId) -> Option<PaneState>,
) -> Option<SerializedNode> {
    match m {
        Member::Pane(id) => {
            let pane = state_of(*id)?.to_wire()?;
            Some(SerializedNode::Pane { id: *id, pane })
        }
        Member::Axis(ax) => {
            let kids: Vec<Option<SerializedNode>> = ax
                .members
                .iter()
                .map(|c| capture_member(c, state_of))
                .collect();
            let keep: Vec<bool> = kids.iter().map(Option::is_some).collect();
            let flexes = surviving_flexes(&ax.flexes, &keep);
            let mut members: Vec<SerializedNode> = kids.into_iter().flatten().collect();
            match members.len() {
                0 => None,
                1 => members.pop(),
                _ => Some(SerializedNode::Axis {
                    id: ax.id,
                    axis: ax.axis,
                    members,
                    flexes,
                }),
            }
        }
    }
}

// ─────────────────────────────── restore ─────────────────────────────────

/// Result of [`restore_tree`].
#[derive(Debug, Clone, PartialEq)]
pub struct RestoredTree {
    /// The rebuilt layout with fresh ids (empty when nothing survived).
    pub layout: WorkspaceLayout,
    /// State per newly created leaf, `(new id, state)` in visual order.
    /// Leaves that were already known (see [`restore_tree_with`]) are not here.
    pub panes: Vec<(PaneId, PaneState)>,
    /// `(file-local id, new id)` for every restored leaf, in visual order.
    /// Duplicate old ids in a corrupt file simply appear twice.
    pub remap: Vec<(PaneId, PaneId)>,
    /// Payload id <-> runtime id of every restored leaf and axis: the tab's
    /// [`PaneIdMap`] (ids of a stored tab are shared between clients, runtime
    /// ids are not).
    pub map: PaneIdMap,
    /// `(new id, label)` of the labelled leaves.
    pub labels: Vec<(PaneId, String)>,
    /// Leaves / nodes discarded as unknown, invalid or too deep.
    pub dropped: usize,
}

impl RestoredTree {
    pub fn is_empty(&self) -> bool {
        self.layout.is_empty()
    }

    /// The new id of the leaf that had file-local id `old` (first match).
    pub fn new_id(&self, old: PaneId) -> Option<PaneId> {
        self.remap.iter().find(|(o, _)| *o == old).map(|(_, n)| *n)
    }
}

struct RestoreCtx<'a> {
    /// Leaves and axes that already have a runtime id (and a view).
    known: &'a PaneIdMap,
    map: PaneIdMap,
    alloc: &'a mut dyn FnMut() -> PaneId,
    keep: &'a dyn Fn(&PaneState) -> bool,
    panes: Vec<(PaneId, PaneState)>,
    remap: Vec<(PaneId, PaneId)>,
    labels: Vec<(PaneId, String)>,
    dropped: usize,
}

fn restore_node(node: &SerializedNode, depth: usize, cx: &mut RestoreCtx<'_>) -> Option<Member> {
    if depth > MAX_TREE_DEPTH {
        cx.dropped += 1;
        return None;
    }
    match node {
        SerializedNode::Pane { id, pane } if cx.known.local(*id).is_some() => {
            let local = cx.known.local(*id)?;
            cx.remap.push((*id, local));
            cx.map.insert(*id, local);
            if let Some(label) = &pane.label {
                cx.labels.push((local, label.clone()));
            }
            Some(Member::Pane(local))
        }
        SerializedNode::Pane { id, pane } => match parse_pane(pane).filter(|s| (cx.keep)(s)) {
            Some(state) => {
                let new = (cx.alloc)();
                cx.remap.push((*id, new));
                cx.map.insert(*id, new);
                cx.panes.push((new, state));
                if let Some(label) = &pane.label {
                    cx.labels.push((new, label.clone()));
                }
                Some(Member::Pane(new))
            }
            None => {
                cx.dropped += 1;
                None
            }
        },
        SerializedNode::Axis {
            id,
            axis,
            members,
            flexes,
        } => {
            let kids: Vec<Option<Member>> = members
                .iter()
                .map(|m| restore_node(m, depth + 1, cx))
                .collect();
            let keep: Vec<bool> = kids.iter().map(Option::is_some).collect();
            let flexes = surviving_flexes(flexes, &keep);
            let mut members: Vec<Member> = kids.into_iter().flatten().collect();
            match members.len() {
                0 => None,
                1 => members.pop(),
                _ => {
                    // An axis the tab already shows keeps its runtime id.
                    // (Id 0 is "no id": local session files never had axis ids.)
                    let known = (*id != 0).then(|| cx.known.local(*id)).flatten();
                    let local = known.unwrap_or_else(|| (cx.alloc)());
                    if *id != 0 {
                        cx.map.insert(*id, local);
                    }
                    Some(Member::Axis(PaneAxis::with_flexes(
                        local, *axis, members, flexes,
                    )))
                }
            }
        }
        SerializedNode::Unknown => {
            cx.dropped += 1;
            None
        }
    }
}

/// Rebuild a layout from a persisted tree with fresh ids from `alloc`.
///
/// Leaves whose kind is unknown, whose state does not parse / validate, or
/// that `keep` rejects (the caller's existence checks: file present, host
/// still configured) are dropped; their siblings absorb the space and axes
/// left with one member collapse into it. Never panics on malformed input;
/// an unusable tree yields an empty layout.
pub fn restore_tree(
    tree: &SerializedTree,
    alloc: &mut dyn FnMut() -> PaneId,
    keep: &dyn Fn(&PaneState) -> bool,
) -> RestoredTree {
    restore_tree_with(tree, &PaneIdMap::default(), alloc, keep)
}

/// [`restore_tree`] for a tree a tab already follows: leaves and axes whose
/// payload id is in `known` keep their runtime id and are neither parsed nor
/// filtered (they have a view); only the others are created (`panes`).
pub fn restore_tree_with(
    tree: &SerializedTree,
    known: &PaneIdMap,
    alloc: &mut dyn FnMut() -> PaneId,
    keep: &dyn Fn(&PaneState) -> bool,
) -> RestoredTree {
    let mut cx = RestoreCtx {
        known,
        map: PaneIdMap::default(),
        alloc,
        keep,
        panes: Vec::new(),
        remap: Vec::new(),
        labels: Vec::new(),
        dropped: 0,
    };
    let root = tree.root.as_ref().and_then(|r| restore_node(r, 0, &mut cx));
    let mut layout = WorkspaceLayout {
        group: PaneGroup { root },
        active: None,
    };
    layout.group.normalize();
    // `normalize` may splice an axis into its parent: forget the ids it dropped.
    let live: std::collections::HashSet<PaneId> = layout.group.all_ids().into_iter().collect();
    cx.map.retain_locals(|local| live.contains(&local));
    cx.map.note_tree(tree);
    let active = tree
        .active
        .and_then(|old| cx.remap.iter().find(|(o, _)| *o == old).map(|(_, n)| *n))
        .or_else(|| layout.group.first_pane());
    layout.active = active;
    RestoredTree {
        layout,
        panes: cx.panes,
        remap: cx.remap,
        map: cx.map,
        labels: cx.labels,
        dropped: cx.dropped,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pane::SplitAxis;
    use crate::pane_group::SplitDirection;
    use crate::pane_ops::test_support::Rng;
    use serde_json::Value;

    fn counter(start: PaneId) -> impl FnMut() -> PaneId {
        let mut n = start;
        move || {
            n += 1;
            n
        }
    }

    fn keep_all(_: &PaneState) -> bool {
        true
    }

    fn local(cwd: &str, sb: Option<&str>) -> PaneSessionSnapshot {
        PaneSessionSnapshot {
            kind: PaneSessionKind::Local,
            cwd: Some(cwd.into()),
            host_id: None,
            scrollback_id: sb.map(Into::into),
            resume_command: None,
            host_session_id: None,
            host_kind: HostKind::App,
        }
    }

    fn single_leaf(state: PaneState) -> SerializedTree {
        SerializedTree {
            root: Some(SerializedNode::Pane {
                id: 1,
                pane: state.to_wire().expect("persistable"),
            }),
            active: Some(1),
        }
    }

    /// One tab `[1 | (2 / 3)]` of local terminals.
    fn sample_snapshot() -> SpacesSnapshotV3 {
        let mut layout = WorkspaceLayout::new(1);
        let mut axis = counter(1000);
        layout.split_pane(1, 2, SplitDirection::Right, &mut axis);
        layout.split_pane(2, 3, SplitDirection::Down, &mut axis);
        let tree = capture_tree(&layout, |_| {
            Some(PaneState::Terminal(local("/a", Some("sb-a"))))
        });
        SpacesSnapshotV3::new(
            vec![SpaceEntryV3 {
                name: "Default".into(),
                session: SessionSnapshotV3::new(
                    WorkspaceIdentity::standalone(),
                    vec![PaneGroupSnapshot {
                        title: Some("build".into()),
                        pinned: false,
                        tree,
                    }],
                    0,
                ),
            }],
            0,
        )
    }

    #[test]
    fn v3_round_trips_through_json_and_is_stamped_3() {
        let snap = sample_snapshot();
        assert_eq!(snap.version, 3);
        let json = serde_json::to_string(&snap).unwrap();
        assert!(json.contains("\"kind\":\"terminal\""), "{json}");
        assert!(json.contains("\"type\":\"axis\""));
        let back: SpacesSnapshotV3 = serde_json::from_str(&json).expect("v3 parses");
        assert_eq!(back, snap);
    }

    #[test]
    fn corrupt_input_is_rejected_not_fatal() {
        for raw in [
            "",
            "garbage",
            "{}",
            "[]",
            "null",
            r#"{"version":3}"#,
            r#"{"version":3,"spaces":"nope"}"#,
        ] {
            assert!(
                serde_json::from_str::<SpacesSnapshotV3>(raw).is_err(),
                "{raw}"
            );
        }
    }

    #[test]
    fn single_ssh_terminal_keeps_its_host() {
        let mut ssh = local("/srv", None);
        ssh.kind = PaneSessionKind::Ssh;
        ssh.host_id = Some("host-1".into());
        let mut tree = single_leaf(PaneState::Terminal(ssh));
        let r = restore_tree(&tree, &mut counter(0), &keep_all);
        assert!(
            matches!(&r.panes[0].1, PaneState::Terminal(t) if t.host_id.as_deref() == Some("host-1"))
        );
        if let Some(SerializedNode::Pane { pane, .. }) = &mut tree.root {
            pane.state["hostId"] = Value::Null;
        }
        assert!(restore_tree(&tree, &mut counter(0), &keep_all).is_empty());
    }

    fn pane(id: PaneId, kind: &str, state: Value) -> SerializedNode {
        SerializedNode::Pane {
            id,
            pane: SerializedPane {
                label: None,
                kind: kind.into(),
                state,
            },
        }
    }

    fn editor(id: PaneId, path: &str) -> SerializedNode {
        pane(id, "editor", serde_json::json!({ "path": path }))
    }

    #[test]
    fn restore_drops_bad_leaves_and_collapses_the_tree() {
        // H[ editor, V[ unknown-kind, preview(empty url) ], editor(bad payload), editor ]
        let tree = SerializedTree {
            root: Some(SerializedNode::Axis {
                id: 1,
                axis: SplitAxis::Horizontal,
                members: vec![
                    editor(1, "/a.rs"),
                    SerializedNode::Axis {
                        id: 2,
                        axis: SplitAxis::Vertical,
                        members: vec![
                            pane(2, "hologram", Value::Null),
                            pane(3, "editor", serde_json::json!({ "path": "  " })),
                        ],
                        flexes: vec![0.5, 0.5],
                    },
                    pane(4, "editor", serde_json::json!({ "path": 42 })),
                    editor(5, "/b.rs"),
                    SerializedNode::Unknown,
                ],
                flexes: vec![0.2, 0.2, 0.2, 0.3, 0.1],
            }),
            active: Some(5),
        };
        let r = restore_tree(&tree, &mut counter(100), &keep_all);
        assert_eq!(r.dropped, 4);
        assert_eq!(r.layout.leaves().len(), 2);
        assert_eq!(r.panes.len(), 2);
        assert_eq!(r.layout.validate_normalized(), Ok(()));
        // Survivors 0.2 and 0.3 renormalise to 0.4 / 0.6.
        match &r.layout.group.root {
            Some(Member::Axis(a)) => {
                assert!((a.flexes[0] - 0.4).abs() < 1e-4, "{:?}", a.flexes);
                assert!((a.flexes[1] - 0.6).abs() < 1e-4);
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(r.layout.active, r.new_id(5));
        assert_eq!(
            r.remap.iter().map(|(o, _)| *o).collect::<Vec<_>>(),
            vec![1, 5]
        );
    }

    #[test]
    fn unknown_node_types_and_kinds_survive_deserialisation() {
        let raw = r#"{"root":{"type":"axis","axis":"horizontal","flexes":[0.5,0.25,0.25],
            "members":[
              {"type":"pane","id":1,"kind":"editor","state":{"path":"/a.rs"}},
              {"type":"hologram","id":2,"shape":"cube"},
              {"type":"pane","id":3,"kind":"from-the-future","state":{"x":1}}]},
            "active":1}"#;
        let tree: SerializedTree = serde_json::from_str(raw).expect("tolerant parse");
        assert_eq!(tree.leaf_count(), 2);
        let r = restore_tree(&tree, &mut counter(0), &keep_all);
        assert_eq!(r.dropped, 2);
        assert_eq!(r.panes.len(), 1);
        assert!(matches!(r.layout.group.root, Some(Member::Pane(_))));
    }

    #[test]
    fn restore_applies_the_callers_keep_filter() {
        let tree = SerializedTree {
            root: Some(SerializedNode::Axis {
                id: 1,
                axis: SplitAxis::Vertical,
                members: vec![editor(1, "/gone.rs"), editor(2, "/here.rs")],
                flexes: vec![0.5, 0.5],
            }),
            active: Some(1),
        };
        let keep = |s: &PaneState| matches!(s, PaneState::Editor(e) if e.path != "/gone.rs");
        let r = restore_tree(&tree, &mut counter(0), &keep);
        assert_eq!(r.layout.leaves().len(), 1);
        // The active leaf was dropped -> falls back to the first survivor.
        assert_eq!(r.layout.active, r.layout.group.first_pane());
        // Collapsed to a bare leaf (no one-member axis left).
        assert!(matches!(r.layout.group.root, Some(Member::Pane(_))));
    }

    #[test]
    fn restore_of_nothing_is_an_empty_layout() {
        let r = restore_tree(&SerializedTree::default(), &mut counter(0), &keep_all);
        assert!(r.is_empty() && r.layout.active.is_none() && r.panes.is_empty());
        let all_bad = SerializedTree {
            root: Some(pane(1, "x", Value::Null)),
            active: Some(1),
        };
        let r = restore_tree(&all_bad, &mut counter(0), &keep_all);
        assert!(r.is_empty());
        assert_eq!(r.dropped, 1);
    }

    #[test]
    fn restore_assigns_fresh_unique_ids_even_for_duplicate_old_ids() {
        let tree = SerializedTree {
            root: Some(SerializedNode::Axis {
                id: 7,
                axis: SplitAxis::Horizontal,
                members: vec![editor(1, "/a"), editor(1, "/b")],
                flexes: vec![],
            }),
            active: Some(1),
        };
        let r = restore_tree(&tree, &mut counter(40), &keep_all);
        assert_eq!(r.layout.validate_normalized(), Ok(()));
        let leaves = r.layout.leaves();
        assert_eq!(leaves.len(), 2);
        assert_ne!(leaves[0], leaves[1]);
        assert!(leaves.iter().all(|l| *l > 40));
        // Missing flexes fall back to an even split; first duplicate wins `active`.
        assert_eq!(r.layout.active, Some(leaves[0]));
    }

    #[test]
    fn absurdly_deep_trees_are_bounded() {
        let mut node = editor(1, "/leaf");
        for i in 0..(MAX_TREE_DEPTH * 3) {
            node = SerializedNode::Axis {
                id: i as PaneId,
                axis: if i % 2 == 0 {
                    SplitAxis::Horizontal
                } else {
                    SplitAxis::Vertical
                },
                members: vec![node, editor(1000 + i as PaneId, "/x")],
                flexes: vec![0.5, 0.5],
            };
        }
        let tree = SerializedTree {
            root: Some(node),
            active: None,
        };
        let r = restore_tree(&tree, &mut counter(0), &keep_all);
        assert!(r.dropped > 0);
        assert_eq!(r.layout.validate_normalized(), Ok(()));
    }

    #[test]
    fn capture_then_restore_preserves_shape_and_skips_transient_panes() {
        let mut l = WorkspaceLayout::new(1);
        let mut axis = counter(1000);
        l.split_pane(1, 2, SplitDirection::Right, &mut axis);
        l.split_pane(2, 3, SplitDirection::Down, &mut axis);
        l.split_pane(3, 4, SplitDirection::Down, &mut axis);
        l.group.set_boundary(1001, 0, 0.3);
        l.set_active(2);

        // 4 is a transient pane (e.g. a git graph) and is not persisted.
        let state_of = |id: PaneId| match id {
            1 => Some(PaneState::Terminal(local("/t", None))),
            2 | 3 => Some(PaneState::Editor(EditorPaneState {
                path: format!("/f{id}.rs"),
                cwd: None,
                state: None,
                preview: false,
            })),
            _ => None,
        };
        let tree = capture_tree(&l, state_of);
        assert_eq!(tree.leaf_count(), 3);
        assert_eq!(tree.active, Some(2));

        let json = serde_json::to_string(&tree).unwrap();
        let tree: SerializedTree = serde_json::from_str(&json).unwrap();
        let r = restore_tree(&tree, &mut counter(50), &keep_all);
        assert_eq!(r.layout.leaves().len(), 3);
        assert_eq!(r.layout.validate_normalized(), Ok(()));
        let kinds: Vec<_> = r.panes.iter().map(|(_, s)| s.kind()).collect();
        assert_eq!(
            kinds,
            vec![PaneKind::Terminal, PaneKind::Editor, PaneKind::Editor]
        );
        assert_eq!(r.layout.active, Some(r.layout.leaves()[1]));
        // Outer ratio kept (0.3 / 0.7).
        match &r.layout.group.root {
            Some(Member::Axis(a)) => assert!((a.flexes[0] - 0.3).abs() < 1e-4, "{:?}", a.flexes),
            other => panic!("{other:?}"),
        }
        // Capturing an empty layout yields an empty tree.
        let empty = capture_tree(&WorkspaceLayout::empty(), |_| None);
        assert_eq!(empty, SerializedTree::default());
    }

    /// Deterministic fuzz: mutate a valid file and make sure parsing and
    /// restoring never panic and always return something coherent.
    #[test]
    fn mutated_files_never_panic() {
        let seeds = [serde_json::to_string(&sample_snapshot()).unwrap()];
        let mut rng = Rng(0xC0FF_EE12_3457);
        for seed in &seeds {
            let bytes = seed.as_bytes();
            for _ in 0..400 {
                let mut b = bytes.to_vec();
                match rng.below(4) {
                    0 => b.truncate(rng.below(b.len())),
                    1 => {
                        let i = rng.below(b.len());
                        b[i] = b"{}[],:\"0aZ -"[rng.below(12)];
                    }
                    2 => {
                        let i = rng.below(b.len());
                        b.remove(i);
                    }
                    _ => {
                        let i = rng.below(b.len());
                        let j = rng.below(b.len());
                        b.swap(i, j);
                    }
                }
                let raw = String::from_utf8_lossy(&b).into_owned();
                if let Ok(snap) = serde_json::from_str::<SpacesSnapshotV3>(&raw) {
                    for space in &snap.spaces {
                        for tab in &space.session.tabs {
                            let r = restore_tree(&tab.tree, &mut counter(0), &keep_all);
                            assert_eq!(r.layout.validate_normalized(), Ok(()), "{raw}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn pane_labels_round_trip_and_old_leaves_load_without_one() {
        let old: SerializedTree = serde_json::from_value(serde_json::json!({
            "root": {"type": "pane", "id": 4, "kind": "terminal", "state": {"kind": "local"}}
        }))
        .expect("old tree");
        assert!(restore_tree(&old, &mut counter(10), &keep_all)
            .labels
            .is_empty());
        assert!(!serde_json::to_string(&old).expect("json").contains("label"));

        let mut tree = old;
        tree.set_labels(|pane| (pane == 4).then(|| "build".to_string()));
        let json = serde_json::to_string(&tree).expect("json");
        let again: SerializedTree = serde_json::from_str(&json).expect("labelled tree");
        let restored = restore_tree(&again, &mut counter(10), &keep_all);
        assert_eq!(
            restored.labels,
            [(restored.panes[0].0, "build".to_string())]
        );
    }

    fn editor_leaf(id: PaneId, path: &str) -> SerializedNode {
        pane(id, "editor", serde_json::json!({"path": path}))
    }

    fn axis_node(id: PaneId, members: Vec<SerializedNode>) -> SerializedNode {
        let n = members.len() as f32;
        SerializedNode::Axis {
            id,
            axis: SplitAxis::Horizontal,
            members,
            flexes: vec![1.0 / n; n as usize],
        }
    }

    #[test]
    fn restore_keeps_the_payload_ids_as_the_tabs_pane_map() {
        let tree = SerializedTree {
            root: Some(axis_node(
                9,
                vec![editor_leaf(4, "/a"), editor_leaf(7, "/b")],
            )),
            active: None,
        };
        let r = restore_tree(&tree, &mut counter(100), &keep_all);
        // Leaves 101/102 (visual order), then the axis.
        assert_eq!((r.map.local(4), r.map.local(7)), (Some(101), Some(102)));
        assert_eq!(r.map.local(9), Some(103));
        assert_eq!(r.map.payload(103), Some(9));
        // New ids are minted above everything the payload holds.
        let mut map = r.map.clone();
        assert_eq!(map.payload_or_mint(500), 10);
    }

    #[test]
    fn restore_with_known_ids_creates_only_the_new_leaves() {
        let tree = SerializedTree {
            root: Some(axis_node(
                9,
                vec![editor_leaf(4, "/a"), editor_leaf(7, "/b")],
            )),
            active: None,
        };
        let first = restore_tree(&tree, &mut counter(100), &keep_all);
        let grown = SerializedTree {
            root: Some(axis_node(
                9,
                vec![
                    editor_leaf(4, "/a"),
                    editor_leaf(7, "/b"),
                    editor_leaf(12, "/c"),
                ],
            )),
            active: None,
        };
        let second = restore_tree_with(&grown, &first.map, &mut counter(200), &keep_all);
        // Known leaves and the axis keep their runtime ids; one new pane.
        assert_eq!(second.layout.group.panes()[..2], [101, 102]);
        assert_eq!(second.panes.len(), 1);
        assert_eq!(second.panes[0].0, 201);
        assert_eq!(second.map.local(12), Some(201));
        assert_eq!(second.map.local(9), Some(103));
        let Some(Member::Axis(axis)) = &second.layout.group.root else {
            panic!("axis")
        };
        assert_eq!(axis.id, 103);
        assert_eq!(second.dropped, 0);
    }

    #[test]
    fn leaves_that_could_not_be_restored_stay_out_of_the_map() {
        let tree = SerializedTree {
            root: Some(axis_node(
                9,
                vec![
                    editor_leaf(4, "/a"),
                    pane(5, "from-the-future", Value::Null),
                ],
            )),
            active: None,
        };
        let r = restore_tree(&tree, &mut counter(0), &keep_all);
        assert_eq!(r.dropped, 1);
        assert_eq!(r.map.local(5), None);
        // The axis collapsed into its only member, so its id is not mapped.
        assert_eq!(r.map.local(9), None);
        assert!(r.map.local(4).is_some());
    }

    #[test]
    fn pane_snapshot_without_scrollback_id_defaults_to_none() {
        let json = r#"{"kind":"local","cwd":"/x","hostId":null}"#;
        let p: PaneSessionSnapshot = serde_json::from_str(json).unwrap();
        assert_eq!(p.scrollback_id, None);
        assert_eq!(p.cwd.as_deref(), Some("/x"));
    }

    #[test]
    fn pane_snapshot_host_fields_are_optional_on_the_wire() {
        let json = r#"{"kind":"local","cwd":"/x","hostId":null}"#;
        let p: PaneSessionSnapshot = serde_json::from_str(json).unwrap();
        assert_eq!(p.host_kind, HostKind::App);
        assert_eq!(p.host_session_id, None);
        // The default (app-bound) is not written.
        let json = serde_json::to_string(&p).unwrap();
        assert!(!json.contains("hostKind") && !json.contains("hostSessionId"));

        let hosted = PaneSessionSnapshot {
            host_kind: HostKind::Detached,
            host_session_id: Some(7),
            ..p
        };
        let json = serde_json::to_string(&hosted).unwrap();
        assert!(json.contains(r#""hostKind":"detached""#));
        assert!(json.contains(r#""hostSessionId":7"#));
        assert_eq!(
            serde_json::from_str::<PaneSessionSnapshot>(&json).unwrap(),
            hosted
        );
    }

    #[test]
    fn pane_snapshot_resume_command_is_optional_on_the_wire() {
        let json = r#"{"kind":"local","cwd":"/x","hostId":null}"#;
        let p: PaneSessionSnapshot = serde_json::from_str(json).unwrap();
        assert_eq!(p.resume_command, None);
        // `None` is not written.
        assert!(!serde_json::to_string(&p).unwrap().contains("resumeCommand"));

        let with = PaneSessionSnapshot {
            resume_command: Some("claude --continue".into()),
            ..p
        };
        let json = serde_json::to_string(&with).unwrap();
        assert!(json.contains(r#""resumeCommand":"claude --continue""#));
        assert_eq!(
            serde_json::from_str::<PaneSessionSnapshot>(&json).unwrap(),
            with
        );
    }
}
