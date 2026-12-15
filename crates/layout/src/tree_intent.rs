// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Pane-tree intents applied to a persisted tab (ADR 0007).
//!
//! The session server stores a tab as a [`PaneGroupSnapshot`] whose leaves are
//! opaque `{kind, state}` payloads. A client sends a [`TreeIntent`]; this
//! module converts the snapshot into a [`WorkspaceLayout`] (leaf payloads
//! parked in a side map keyed by [`PaneId`]), runs the existing pane
//! operations, and converts back. Pane and axis ids are the stored ones and
//! are never re-minted; new ids are `max(existing) + 1`, so the result is
//! deterministic. A stored tree carries no `active` leaf (focus is per client).

use std::collections::HashMap;
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::pane::{CloseOutcome, PaneId};
use crate::pane_group::{Member, PaneAxis, SplitDirection, WorkspaceLayout};
use crate::pane_ops::{DropZone, TreeError};
use crate::snapshot::{PaneGroupSnapshot, SerializedNode, SerializedPane, SerializedTree};

/// One structural edit of a tab's pane tree.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TreeIntent {
    /// Insert `new_leaf` next to `pane` on the `direction` edge (`up`/`left`
    /// place it before `pane`). The new leaf becomes active.
    SplitPane {
        pane: PaneId,
        direction: SplitDirection,
        new_leaf: SerializedPane,
        /// Equalise the sizes around the new pane (the client's
        /// `autobalanceSplits` decision, minimum sizes already checked);
        /// otherwise only the user's moved dividers are carried over.
        #[serde(default)]
        balance: bool,
    },
    /// Remove a leaf. Closing the last leaf removes the tab, see
    /// [`TreeOutcome::RemoveTab`]. `balance` as for `SplitPane`.
    ClosePane {
        pane: PaneId,
        #[serde(default)]
        balance: bool,
    },
    /// Move the divider after member `boundary` of axis `axis` to `fraction`
    /// of that axis.
    ResizeSplit {
        axis: PaneId,
        boundary: usize,
        fraction: f32,
    },
    /// Give axis `axis` an even split again.
    ResetAxis { axis: PaneId },
    /// Drop `pane` on `target` at `edge`: an edge splits `target`, `centre`
    /// swaps the two.
    MovePane {
        pane: PaneId,
        target: PaneId,
        edge: DropZone,
    },
    /// Replace the opaque `state` of a leaf (its kind and label stay).
    SetLeafState { pane: PaneId, state: Value },
    /// Set (or clear with `null`) the tab's user title.
    SetTitle { title: Option<String> },
}

/// Why an intent was refused. The snapshot is left unchanged.
#[derive(Debug, Clone, PartialEq)]
pub enum TreeIntentError {
    /// The id is not a leaf of the tab.
    UnknownPane(PaneId),
    /// The stored tree breaks a structural invariant or has unknown nodes.
    Malformed(String),
    /// The operation does not apply (same pane, single pane, bad boundary...).
    InvalidTarget(String),
}

impl fmt::Display for TreeIntentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownPane(id) => write!(f, "pane {id} is not in this tab"),
            Self::Malformed(why) => write!(f, "stored pane tree is malformed: {why}"),
            Self::InvalidTarget(why) => write!(f, "invalid pane intent: {why}"),
        }
    }
}

impl std::error::Error for TreeIntentError {}

/// Result of a successful [`apply_intent`].
#[derive(Debug, Clone, PartialEq)]
pub enum TreeOutcome {
    /// The tab's new snapshot.
    Updated(PaneGroupSnapshot),
    /// The last pane was closed: the tab is empty and must be removed
    /// (an empty tree is never stored).
    RemoveTab,
}

/// Apply `intent` to `group`.
pub fn apply_intent(
    mut group: PaneGroupSnapshot,
    intent: TreeIntent,
) -> Result<TreeOutcome, TreeIntentError> {
    match intent {
        TreeIntent::SetTitle { title } => group.title = title,
        TreeIntent::SetLeafState { pane, state } => {
            let leaf = group
                .tree
                .root
                .as_mut()
                .and_then(|root| find_leaf(root, pane))
                .ok_or(TreeIntentError::UnknownPane(pane))?;
            leaf.state = state;
        }
        structural => {
            let (mut layout, mut leaves) = from_tree(&group.tree)?;
            let mut next = layout.group.all_ids().into_iter().max().unwrap_or(0);
            let mut alloc = move || {
                next += 1;
                next
            };
            match structural {
                TreeIntent::SplitPane {
                    pane,
                    direction,
                    new_leaf,
                    balance,
                } => {
                    if !layout.group.find_pane(pane) {
                        return Err(TreeIntentError::UnknownPane(pane));
                    }
                    let before = layout.group.clone();
                    let new_pane = alloc();
                    if !layout.split_pane(pane, new_pane, direction, &mut alloc) {
                        return Err(TreeIntentError::InvalidTarget("split refused".into()));
                    }
                    layout.group.settle(&before, Some(pane), balance);
                    leaves.insert(new_pane, new_leaf);
                }
                TreeIntent::ClosePane { pane, balance } => {
                    let before = layout.group.clone();
                    match layout.close_pane(pane) {
                        CloseOutcome::Closed { .. } => {
                            layout.group.settle(&before, None, balance);
                            leaves.remove(&pane);
                        }
                        CloseOutcome::LastPane => return Ok(TreeOutcome::RemoveTab),
                        CloseOutcome::NotFound => return Err(TreeIntentError::UnknownPane(pane)),
                    }
                }
                TreeIntent::ResetAxis { axis } => {
                    if !layout.reset_axis(axis) {
                        return Err(TreeIntentError::InvalidTarget(format!("no axis {axis}")));
                    }
                }
                TreeIntent::ResizeSplit {
                    axis,
                    boundary,
                    fraction,
                } => {
                    if !fraction.is_finite() || !layout.set_boundary(axis, boundary, fraction) {
                        return Err(TreeIntentError::InvalidTarget(format!(
                            "no boundary {boundary} on axis {axis}"
                        )));
                    }
                }
                TreeIntent::MovePane { pane, target, edge } => {
                    for id in [pane, target] {
                        if !layout.group.find_pane(id) {
                            return Err(TreeIntentError::UnknownPane(id));
                        }
                    }
                    let before = layout.group.clone();
                    if !layout.move_pane(pane, target, edge, &mut alloc) {
                        return Err(TreeIntentError::InvalidTarget(
                            "cannot move a pane onto itself or within a single pane".into(),
                        ));
                    }
                    // A move within the tab opens and closes nothing.
                    layout.group.settle(&before, Some(target), false);
                }
                TreeIntent::SetLeafState { .. } | TreeIntent::SetTitle { .. } => {}
            }
            group.tree = to_tree(&layout, &mut leaves)?;
        }
    }
    Ok(TreeOutcome::Updated(group))
}

fn find_leaf(node: &mut SerializedNode, target: PaneId) -> Option<&mut SerializedPane> {
    match node {
        SerializedNode::Pane { id, pane } if *id == target => Some(pane),
        SerializedNode::Axis { members, .. } => {
            members.iter_mut().find_map(|m| find_leaf(m, target))
        }
        _ => None,
    }
}

/// Convert a stored tree into a layout plus the leaf payloads by id.
pub fn from_tree(
    tree: &SerializedTree,
) -> Result<(WorkspaceLayout, HashMap<PaneId, SerializedPane>), TreeIntentError> {
    fn member(
        node: &SerializedNode,
        leaves: &mut HashMap<PaneId, SerializedPane>,
    ) -> Result<Member, TreeIntentError> {
        match node {
            SerializedNode::Pane { id, pane } => {
                leaves.insert(*id, pane.clone());
                Ok(Member::Pane(*id))
            }
            SerializedNode::Axis {
                id,
                axis,
                members,
                flexes,
            } => {
                let members = members
                    .iter()
                    .map(|m| member(m, leaves))
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(Member::Axis(PaneAxis::with_flexes(
                    *id,
                    *axis,
                    members,
                    flexes.clone(),
                )))
            }
            SerializedNode::Unknown => Err(TreeIntentError::Malformed("unknown node".into())),
        }
    }
    let mut leaves = HashMap::new();
    let root = tree
        .root
        .as_ref()
        .map(|r| member(r, &mut leaves))
        .transpose()?;
    let mut layout = WorkspaceLayout {
        group: crate::pane_group::PaneGroup { root },
        active: None,
    };
    layout
        .group
        .validate()
        .map_err(|e: TreeError| TreeIntentError::Malformed(format!("{e:?}")))?;
    layout.active = tree
        .active
        .filter(|a| layout.group.find_pane(*a))
        .or_else(|| layout.group.first_pane());
    Ok((layout, leaves))
}

/// Convert a layout back, moving each leaf payload out of `leaves`.
pub fn to_tree(
    layout: &WorkspaceLayout,
    leaves: &mut HashMap<PaneId, SerializedPane>,
) -> Result<SerializedTree, TreeIntentError> {
    fn node(
        m: &Member,
        leaves: &mut HashMap<PaneId, SerializedPane>,
    ) -> Result<SerializedNode, TreeIntentError> {
        match m {
            Member::Pane(id) => Ok(SerializedNode::Pane {
                id: *id,
                pane: leaves.remove(id).ok_or(TreeIntentError::UnknownPane(*id))?,
            }),
            Member::Axis(ax) => Ok(SerializedNode::Axis {
                id: ax.id,
                axis: ax.axis,
                members: ax
                    .members
                    .iter()
                    .map(|c| node(c, leaves))
                    .collect::<Result<_, _>>()?,
                flexes: ax.flexes.clone(),
            }),
        }
    }
    let root = layout
        .group
        .root
        .as_ref()
        .map(|r| node(r, leaves))
        .transpose()?;
    // The focused pane is per-client view state: a stored tree has none.
    Ok(SerializedTree { root, active: None })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pane::SplitAxis;
    use crate::snapshot::first_leaf_id;
    use serde_json::json;

    fn leaf(kind: &str, state: Value) -> SerializedPane {
        SerializedPane {
            kind: kind.into(),
            state,
            label: None,
        }
    }

    fn pane(id: PaneId, kind: &str, state: Value) -> SerializedNode {
        SerializedNode::Pane {
            id,
            pane: leaf(kind, state),
        }
    }

    fn single() -> PaneGroupSnapshot {
        PaneGroupSnapshot {
            title: Some("t".into()),
            pinned: false,
            tree: SerializedTree {
                root: Some(pane(1, "from-the-future", json!({"a": [1, 2]}))),
                active: None,
            },
        }
    }

    fn pair() -> PaneGroupSnapshot {
        PaneGroupSnapshot {
            title: None,
            pinned: false,
            tree: SerializedTree {
                root: Some(SerializedNode::Axis {
                    id: 10,
                    axis: SplitAxis::Horizontal,
                    members: vec![pane(1, "editor", json!(1)), pane(2, "terminal", json!(2))],
                    flexes: vec![0.5, 0.5],
                }),
                active: None,
            },
        }
    }

    fn updated(g: PaneGroupSnapshot, i: TreeIntent) -> PaneGroupSnapshot {
        match apply_intent(g, i).unwrap() {
            TreeOutcome::Updated(g) => g,
            TreeOutcome::RemoveTab => panic!("tab removed"),
        }
    }

    #[test]
    fn split_then_close_restores_the_tree() {
        for original in [single(), pair()] {
            let target = 1;
            let split = updated(
                original.clone(),
                TreeIntent::SplitPane {
                    pane: target,
                    direction: SplitDirection::Down,
                    new_leaf: leaf("editor", json!({"n": 1})),
                    balance: false,
                },
            );
            assert_eq!(split.tree.leaf_count(), original.tree.leaf_count() + 1);
            let new = crate::tree_sync::tree_ids(&original.tree)
                .into_iter()
                .max()
                .unwrap()
                + 1;
            assert!(crate::tree_sync::tree_ids(&split.tree).contains(&new));
            let back = updated(
                split,
                TreeIntent::ClosePane {
                    pane: new,
                    balance: false,
                },
            );
            assert_eq!(back.tree.root, original.tree.root);
            assert_eq!(back.tree.active, None);
        }
    }

    #[test]
    fn closing_the_last_pane_removes_the_tab() {
        assert_eq!(
            apply_intent(
                single(),
                TreeIntent::ClosePane {
                    pane: 1,
                    balance: false
                }
            ),
            Ok(TreeOutcome::RemoveTab)
        );
    }

    #[test]
    fn set_leaf_state_touches_only_that_leaf() {
        let out = updated(
            pair(),
            TreeIntent::SetLeafState {
                pane: 2,
                state: json!({"cwd": "/x"}),
            },
        );
        let mut expect = pair();
        let Some(SerializedNode::Axis { members, .. }) = &mut expect.tree.root else {
            unreachable!()
        };
        members[1] = pane(2, "terminal", json!({"cwd": "/x"}));
        assert_eq!(out, expect);
    }

    #[test]
    fn set_title_and_resize() {
        let out = updated(
            pair(),
            TreeIntent::SetTitle {
                title: Some("x".into()),
            },
        );
        assert_eq!(out.title.as_deref(), Some("x"));
        let out = updated(
            pair(),
            TreeIntent::ResizeSplit {
                axis: 10,
                boundary: 0,
                fraction: 0.3,
            },
        );
        let Some(SerializedNode::Axis { flexes, .. }) = out.tree.root else {
            unreachable!()
        };
        assert!((flexes[0] - 0.3).abs() < 1e-4 && (flexes[1] - 0.7).abs() < 1e-4);
        assert!(apply_intent(
            pair(),
            TreeIntent::ResizeSplit {
                axis: 99,
                boundary: 0,
                fraction: 0.3
            }
        )
        .is_err());
    }

    fn flexes_of(g: &PaneGroupSnapshot) -> Vec<f32> {
        let Some(SerializedNode::Axis { flexes, .. }) = &g.tree.root else {
            panic!("axis")
        };
        flexes.clone()
    }

    #[test]
    fn reset_axis_evens_the_split() {
        let uneven = updated(
            pair(),
            TreeIntent::ResizeSplit {
                axis: 10,
                boundary: 0,
                fraction: 0.2,
            },
        );
        assert!((flexes_of(&uneven)[0] - 0.2).abs() < 1e-4);
        let even = updated(uneven, TreeIntent::ResetAxis { axis: 10 });
        assert_eq!(flexes_of(&even), vec![0.5, 0.5]);
        assert!(apply_intent(pair(), TreeIntent::ResetAxis { axis: 99 }).is_err());
    }

    #[test]
    fn balance_keeps_a_dragged_divider_while_evening_the_rest() {
        let uneven = updated(
            pair(),
            TreeIntent::ResizeSplit {
                axis: 10,
                boundary: 0,
                fraction: 0.2,
            },
        );
        let split = |balance| TreeIntent::SplitPane {
            pane: 2,
            direction: SplitDirection::Right,
            new_leaf: leaf("editor", Value::Null),
            balance,
        };
        let balanced = flexes_of(&updated(uneven.clone(), split(true)));
        assert!((balanced[0] - 0.2).abs() < 1e-4, "{balanced:?}");
        assert!((balanced[1] - balanced[2]).abs() < 1e-4, "{balanced:?}");
        let plain = flexes_of(&updated(uneven, split(false)));
        assert!(
            plain.iter().all(|f| (f - 1.0 / 3.0).abs() < 1e-4),
            "{plain:?}"
        );
        let even = flexes_of(&updated(pair(), split(true)));
        assert!(
            even.iter().all(|f| (f - 1.0 / 3.0).abs() < 1e-4),
            "{even:?}"
        );
    }

    #[test]
    fn move_pane_swaps_on_centre_and_splits_on_edge() {
        let swapped = updated(
            pair(),
            TreeIntent::MovePane {
                pane: 1,
                target: 2,
                edge: DropZone::Centre,
            },
        );
        let Some(SerializedNode::Axis { members, .. }) = &swapped.tree.root else {
            unreachable!()
        };
        assert_eq!(first_leaf_id(&members[0]), Some(2));
        let moved = updated(
            pair(),
            TreeIntent::MovePane {
                pane: 1,
                target: 2,
                edge: DropZone::Bottom,
            },
        );
        assert_eq!(moved.tree.leaf_count(), 2);
        let Some(SerializedNode::Axis { axis, .. }) = &moved.tree.root else {
            unreachable!()
        };
        assert_eq!(*axis, SplitAxis::Vertical);
    }

    #[test]
    fn invalid_pane_ids_error() {
        for intent in [
            TreeIntent::ClosePane {
                pane: 7,
                balance: false,
            },
            TreeIntent::SetLeafState {
                pane: 7,
                state: Value::Null,
            },
            TreeIntent::SplitPane {
                pane: 7,
                direction: SplitDirection::Left,
                new_leaf: leaf("editor", Value::Null),
                balance: false,
            },
            TreeIntent::MovePane {
                pane: 1,
                target: 7,
                edge: DropZone::Left,
            },
        ] {
            assert_eq!(
                apply_intent(pair(), intent),
                Err(TreeIntentError::UnknownPane(7))
            );
        }
        assert!(matches!(
            apply_intent(
                pair(),
                TreeIntent::MovePane {
                    pane: 1,
                    target: 1,
                    edge: DropZone::Left
                }
            ),
            Err(TreeIntentError::InvalidTarget(_))
        ));
    }

    #[test]
    fn opaque_leaves_round_trip_untouched() {
        let g = pair();
        let (layout, mut leaves) = from_tree(&g.tree).unwrap();
        assert_eq!(to_tree(&layout, &mut leaves).unwrap(), g.tree);
        let mut labelled = pair();
        let Some(SerializedNode::Axis { members, .. }) = &mut labelled.tree.root else {
            unreachable!()
        };
        members[0] = SerializedNode::Pane {
            id: 1,
            pane: SerializedPane {
                kind: "x-future".into(),
                state: json!({"deep": {"k": [null, 1.5]}}),
                label: Some("L".into()),
            },
        };
        let out = updated(
            labelled.clone(),
            TreeIntent::SplitPane {
                pane: 2,
                direction: SplitDirection::Right,
                new_leaf: leaf("editor", Value::Null),
                balance: false,
            },
        );
        let Some(SerializedNode::Axis { members: after, .. }) = &out.tree.root else {
            unreachable!()
        };
        let Some(SerializedNode::Axis {
            members: before, ..
        }) = &labelled.tree.root
        else {
            unreachable!()
        };
        assert_eq!(after[0], before[0]);
    }

    #[test]
    fn intent_wire_shape() {
        let v = serde_json::to_value(TreeIntent::ClosePane {
            pane: 3,
            balance: false,
        })
        .unwrap();
        assert_eq!(
            v,
            json!({"kind": "close_pane", "pane": 3, "balance": false})
        );
        let back: TreeIntent =
            serde_json::from_value(json!({"kind": "close_pane", "pane": 3})).unwrap();
        assert_eq!(
            back,
            TreeIntent::ClosePane {
                pane: 3,
                balance: false
            }
        );
    }
}
