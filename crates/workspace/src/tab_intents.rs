// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Pure parts of the push-first tab actions (ADR 0007 decision 3): turning a
//! user action into the server changes that express it, and the per-window
//! queue that sends them one at a time.
//!
//! A tab action does not touch the open tabs. It queues changes here; the
//! window sends them in order, waits for the server's push of each commit
//! (which carries the next revision), and only then changes the open tabs by
//! reconciling with the pushed snapshot, like for any other client.

use std::collections::VecDeque;

use labonair_layout::snapshot::{scrollback_keys, PaneGroupSnapshot};
use labonair_layout::tree_intent::{apply_intent, TreeIntent, TreeOutcome};
use labonair_workspace_storage::{SpaceId, StoredSpace, StoredTab, TabId, WorkspaceChange};
use serde_json::Value;

/// The user-visible metadata a tab payload carries beside its pane tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TabMeta {
    pub title: Option<String>,
    pub pinned: bool,
}

pub(crate) fn tab_meta(payload: &Value) -> TabMeta {
    TabMeta {
        title: payload
            .get("title")
            .and_then(Value::as_str)
            .map(str::to_owned),
        pinned: payload
            .get("pinned")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    }
}

fn with_meta(tab: &StoredTab, meta: &TabMeta) -> StoredTab {
    let mut tab = tab.clone();
    if let Value::Object(map) = &mut tab.payload {
        map.insert(
            "title".into(),
            meta.title.clone().map_or(Value::Null, Value::String),
        );
        map.insert("pinned".into(), Value::Bool(meta.pinned));
    }
    tab
}

/// `remote` differs from `base` only in title and pin state: the tab's panes
/// keep their views and only the metadata is applied in place.
pub(crate) fn meta_only_change(base: &Value, remote: &Value) -> bool {
    fn without_meta(value: &Value) -> Value {
        let mut value = value.clone();
        if let Value::Object(map) = &mut value {
            map.remove("title");
            map.remove("pinned");
        }
        value
    }
    base != remote && without_meta(base) == without_meta(remote)
}

/// Rename a tab (`None` clears the user title).
pub(crate) fn rename_changes(tab: &StoredTab, title: Option<String>) -> Vec<WorkspaceChange> {
    let meta = TabMeta {
        title,
        ..tab_meta(&tab.payload)
    };
    if meta == tab_meta(&tab.payload) {
        return Vec::new();
    }
    vec![WorkspaceChange::UpdateTab {
        tab: with_meta(tab, &meta),
    }]
}

/// Pin or unpin a tab. Pinned tabs form the front group of their Space, so
/// the tab also moves to where the pinned/unpinned boundary puts it.
pub(crate) fn pin_changes(tabs: &[StoredTab], id: TabId, pinned: bool) -> Vec<WorkspaceChange> {
    let Some(tab) = tabs.iter().find(|tab| tab.id == id) else {
        return Vec::new();
    };
    let meta = tab_meta(&tab.payload);
    if meta.pinned == pinned {
        return Vec::new();
    }
    let updated = with_meta(tab, &TabMeta { pinned, ..meta });
    let mut ordered: Vec<(TabId, bool)> = tabs
        .iter()
        .map(|t| {
            let is_pinned = if t.id == id {
                pinned
            } else {
                tab_meta(&t.payload).pinned
            };
            (t.id, is_pinned)
        })
        .collect();
    ordered.sort_by_key(|(_, pinned)| !pinned);
    let from = tabs.iter().position(|t| t.id == id);
    let to = ordered.iter().position(|(t, _)| *t == id);
    let mut changes = vec![WorkspaceChange::UpdateTab { tab: updated }];
    if let (Some(from), Some(to)) = (from, to) {
        if from != to {
            changes.push(WorkspaceChange::MoveTab {
                tab_id: id,
                position: to as u32,
            });
        }
    }
    changes
}

/// Drop `dragged` where `target` is in the server's tab order.
pub(crate) fn move_changes(
    tabs: &[StoredTab],
    dragged: TabId,
    target: TabId,
) -> Vec<WorkspaceChange> {
    let (Some(from), Some(to)) = (
        tabs.iter().position(|t| t.id == dragged),
        tabs.iter().position(|t| t.id == target),
    ) else {
        return Vec::new();
    };
    if from == to || tab_meta(&tabs[from].payload).pinned != tab_meta(&tabs[to].payload).pinned {
        return Vec::new();
    }
    vec![WorkspaceChange::MoveTab {
        tab_id: dragged,
        position: to as u32,
    }]
}

/// What the user asked for on a tab. It is turned into server changes only
/// when it is sent ([`TabIntent::resolve`]), against the snapshot that includes
/// every earlier intent, so positions are never stale.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum TabIntent {
    /// A new tab at the end of the Space.
    Add(StoredTab),
    Close(TabId),
    /// Drop `dragged` where `target` is.
    Move {
        dragged: TabId,
        target: TabId,
    },
    MoveToSpace {
        tab: TabId,
        destination: SpaceId,
        position: u32,
    },
    Rename {
        tab: TabId,
        title: Option<String>,
    },
    Pin {
        tab: TabId,
        pinned: bool,
    },
    /// A change of one tab's pane tree. The panes are named by their stored
    /// ids; the server applies it (`WorkspaceTreeIntent`).
    Pane {
        tab: TabId,
        intent: TreeIntent,
    },
}

/// How an intent goes to the server.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Plan {
    /// Nothing left to do: the tab or pane is gone, nothing would change.
    Nothing,
    Changes(Vec<WorkspaceChange>),
    /// A pane intent for the server to apply to `tab`.
    Tree {
        tab: TabId,
        intent: TreeIntent,
    },
    MoveToSpace {
        tab: TabId,
        destination: SpaceId,
        position: u32,
    },
}

impl TabIntent {
    /// How this intent is sent against the newest snapshot `space`.
    pub(crate) fn plan(&self, space: &StoredSpace) -> Plan {
        if let Self::Pane { tab, intent } = self {
            // The same check the server makes: an intent it would refuse (a
            // pane another client closed) is dropped here instead.
            return match self.pane_outcome(space) {
                Some(_) => Plan::Tree {
                    tab: *tab,
                    intent: intent.clone(),
                },
                None => Plan::Nothing,
            };
        }
        if let Self::MoveToSpace {
            tab,
            destination,
            position,
        } = self
        {
            return if space.tabs.iter().any(|stored| stored.id == *tab) {
                Plan::MoveToSpace {
                    tab: *tab,
                    destination: *destination,
                    position: *position,
                }
            } else {
                Plan::Nothing
            };
        }
        let changes = self.resolve(space);
        if changes.is_empty() {
            Plan::Nothing
        } else {
            Plan::Changes(changes)
        }
    }

    /// What the server would make of a pane intent on `space`.
    fn pane_outcome(&self, space: &StoredSpace) -> Option<(StoredTab, TreeOutcome)> {
        let Self::Pane { tab, intent } = self else {
            return None;
        };
        let stored = space.tabs.iter().find(|stored| stored.id == *tab)?;
        let group: PaneGroupSnapshot = serde_json::from_value(stored.payload.clone()).ok()?;
        let outcome = apply_intent(group, intent.clone()).ok()?;
        Some((stored.clone(), outcome))
    }

    /// Scrollback keys of sessions this intent created for itself: they end
    /// with it when it is never sent.
    pub(crate) fn new_session_keys(&self) -> Vec<String> {
        match self {
            Self::Add(tab) => tab.scrollback_keys.clone(),
            Self::Pane {
                intent: TreeIntent::SplitPane { new_leaf, .. },
                ..
            } if new_leaf.kind == labonair_layout::snapshot::leaf_kind::TERMINAL => new_leaf
                .state
                .get("scrollbackId")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .into_iter()
                .collect(),
            _ => Vec::new(),
        }
    }

    /// The changes that express this intent on `space`, for the final commit
    /// at quit (a pane intent is applied here the way the server would).
    /// Empty when it no longer applies (the tab is gone, nothing would change).
    pub(crate) fn resolve(&self, space: &StoredSpace) -> Vec<WorkspaceChange> {
        let find = |id: TabId| space.tabs.iter().find(|tab| tab.id == id);
        match self {
            Self::Pane { tab, .. } => match self.pane_outcome(space) {
                Some((_, TreeOutcome::RemoveTab)) => {
                    vec![WorkspaceChange::RemoveTab { tab_id: *tab }]
                }
                Some((mut stored, TreeOutcome::Updated(group))) => {
                    let Ok(payload) = serde_json::to_value(&group) else {
                        return Vec::new();
                    };
                    stored.payload = payload;
                    stored.scrollback_keys = scrollback_keys(&group.tree);
                    vec![WorkspaceChange::UpdateTab { tab: stored }]
                }
                None => Vec::new(),
            },
            Self::Add(tab) if find(tab.id).is_none() => vec![WorkspaceChange::AddTab {
                tab: tab.clone(),
                position: space.tabs.len() as u32,
            }],
            Self::Add(_) => Vec::new(),
            Self::Close(id) if find(*id).is_some() => {
                vec![WorkspaceChange::RemoveTab { tab_id: *id }]
            }
            Self::Close(_) => Vec::new(),
            Self::Move { dragged, target } => move_changes(&space.tabs, *dragged, *target),
            Self::MoveToSpace { .. } => Vec::new(),
            Self::Rename { tab, title } => find(*tab)
                .map(|tab| rename_changes(tab, title.clone()))
                .unwrap_or_default(),
            Self::Pin { tab, pinned } => pin_changes(&space.tabs, *tab, *pinned),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Queued {
    intent: TabIntent,
    retried: bool,
}

/// How the server answered a sent intent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SendOutcome {
    Committed,
    /// Another client committed first (`WorkspaceConflict`).
    Conflict,
    Failed,
}

/// What to do after [`IntentQueue::finished`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum After {
    /// Reload the Space, then send the same intent again.
    Reload,
    /// The intent is dropped; tell the user.
    Report,
    Continue,
}

/// Intents of one window, sent strictly one at a time and in order. The next
/// one waits until the previous commit's push is in (the caller's job) and,
/// after a conflict, until the reloaded Space arrived.
#[derive(Debug, Default)]
pub(crate) struct IntentQueue {
    items: VecDeque<Queued>,
    in_flight: Option<Queued>,
    reloading: bool,
}

impl IntentQueue {
    /// Queue `intent`. One that is already waiting or being sent is not
    /// queued twice (a repeated close of one tab).
    pub(crate) fn push(&mut self, intent: TabIntent) {
        if self
            .items
            .iter()
            .chain(&self.in_flight)
            .any(|queued| queued.intent == intent)
        {
            return;
        }
        // A newer state of a leaf replaces one still waiting.
        if let TabIntent::Pane {
            tab,
            intent: TreeIntent::SetLeafState { pane, .. },
        } = &intent
        {
            self.items.retain(|queued| {
                !matches!(&queued.intent, TabIntent::Pane {
                    tab: other,
                    intent: TreeIntent::SetLeafState { pane: other_pane, .. },
                } if other == tab && other_pane == pane)
            });
        }
        self.items.push_back(Queued {
            intent,
            retried: false,
        });
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.items.is_empty() && self.in_flight.is_none()
    }

    /// Take the next intent to send, if nothing is being sent or reloaded.
    pub(crate) fn start(&mut self) -> Option<TabIntent> {
        if self.in_flight.is_some() || self.reloading {
            return None;
        }
        let next = self.items.pop_front()?;
        let intent = next.intent.clone();
        self.in_flight = Some(next);
        Some(intent)
    }

    pub(crate) fn finished(&mut self, outcome: SendOutcome) -> After {
        let Some(mut sent) = self.in_flight.take() else {
            return After::Continue;
        };
        match outcome {
            SendOutcome::Committed => After::Continue,
            SendOutcome::Conflict if !sent.retried => {
                sent.retried = true;
                self.items.push_front(sent);
                self.reloading = true;
                After::Reload
            }
            SendOutcome::Conflict | SendOutcome::Failed => After::Report,
        }
    }

    /// The reloaded Space after a conflict is in.
    pub(crate) fn reloaded(&mut self) {
        self.reloading = false;
    }

    /// Take every intent that is still unsent. One that is being sent is
    /// left to its result.
    pub(crate) fn drain(&mut self) -> Vec<TabIntent> {
        self.reloading = false;
        self.items.drain(..).map(|queued| queued.intent).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tab(pinned: bool, title: Option<&str>) -> StoredTab {
        StoredTab {
            id: TabId::new(),
            payload: json!({"title": title, "pinned": pinned, "tree": {"root": null}}),
            scrollback_keys: Vec::new(),
        }
    }

    #[test]
    fn rename_updates_only_the_title_and_ignores_no_ops() {
        let a = tab(false, None);
        let changes = rename_changes(&a, Some("Build".into()));
        let [WorkspaceChange::UpdateTab { tab: updated }] = changes.as_slice() else {
            panic!("one update expected, got {changes:?}");
        };
        assert_eq!(updated.id, a.id);
        assert_eq!(updated.payload["title"], json!("Build"));
        assert_eq!(updated.payload["tree"], a.payload["tree"]);
        assert!(meta_only_change(&a.payload, &updated.payload));
        assert!(rename_changes(&a, None).is_empty());
        let cleared = rename_changes(updated, None);
        assert_eq!(tab_meta(&cleared_payload(&cleared)).title, None);
    }

    fn cleared_payload(changes: &[WorkspaceChange]) -> Value {
        match &changes[0] {
            WorkspaceChange::UpdateTab { tab } => tab.payload.clone(),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn pinning_moves_the_tab_behind_the_pinned_group() {
        let (p, a, b) = (tab(true, None), tab(false, None), tab(false, None));
        let tabs = [p.clone(), a.clone(), b.clone()];
        let changes = pin_changes(&tabs, b.id, true);
        assert_eq!(changes.len(), 2);
        assert!(matches!(
            &changes[0],
            WorkspaceChange::UpdateTab { tab } if tab_meta(&tab.payload).pinned
        ));
        assert_eq!(
            changes[1],
            WorkspaceChange::MoveTab {
                tab_id: b.id,
                position: 1
            }
        );
        let q = tab(true, None);
        let tabs = [p.clone(), q.clone(), a.clone()];
        let changes = pin_changes(&tabs, p.id, false);
        assert_eq!(
            changes[1],
            WorkspaceChange::MoveTab {
                tab_id: p.id,
                position: 1
            }
        );
        assert_eq!(pin_changes(&[p.clone(), a.clone()], p.id, false).len(), 1);
        let tabs = [p.clone(), a.clone()];
        assert!(pin_changes(&tabs, a.id, false).is_empty());
        assert!(pin_changes(&tabs, TabId::new(), true).is_empty());
        let tabs = [a.clone(), b.clone()];
        assert_eq!(pin_changes(&tabs, a.id, true).len(), 1);
    }

    #[test]
    fn a_tab_moves_to_the_target_slot_but_not_across_the_pin_boundary() {
        let (p, a, b) = (tab(true, None), tab(false, None), tab(false, None));
        let tabs = [p.clone(), a.clone(), b.clone()];
        assert_eq!(
            move_changes(&tabs, b.id, a.id),
            vec![WorkspaceChange::MoveTab {
                tab_id: b.id,
                position: 1
            }]
        );
        assert!(move_changes(&tabs, b.id, p.id).is_empty());
        assert!(move_changes(&tabs, a.id, a.id).is_empty());
        assert!(move_changes(&tabs, a.id, TabId::new()).is_empty());
    }

    #[test]
    fn cross_space_moves_follow_pending_tab_changes_in_the_intent_queue() {
        let tab = tab(false, None);
        let destination = SpaceId::new();
        let rename = TabIntent::Rename {
            tab: tab.id,
            title: Some("Renamed before moving".into()),
        };
        let move_tab = TabIntent::MoveToSpace {
            tab: tab.id,
            destination,
            position: 0,
        };
        let mut queue = IntentQueue::default();
        queue.push(rename.clone());
        queue.push(move_tab.clone());

        assert_eq!(queue.start(), Some(rename));
        assert_eq!(queue.finished(SendOutcome::Committed), After::Continue);
        assert_eq!(queue.start(), Some(move_tab));
    }

    #[test]
    fn meta_only_changes_are_told_from_tree_changes() {
        let base = json!({"title": null, "pinned": false, "tree": 1});
        assert!(meta_only_change(
            &base,
            &json!({"title": "x", "pinned": true, "tree": 1})
        ));
        assert!(!meta_only_change(&base, &base));
        assert!(!meta_only_change(
            &base,
            &json!({"title": "x", "pinned": false, "tree": 2})
        ));
    }

    fn space(tabs: Vec<StoredTab>) -> StoredSpace {
        StoredSpace {
            id: labonair_workspace_storage::SpaceId::new(),
            name: "s".into(),
            identity: json!(null),
            revision: 1,
            last_used_sequence: 0,
            tabs,
            participant_count: 1,
        }
    }

    #[test]
    fn intents_resolve_against_the_snapshot_they_are_sent_on() {
        let (a, b) = (tab(false, None), tab(false, None));
        let new = tab(false, None);
        let s = space(vec![a.clone(), b.clone()]);
        assert_eq!(
            TabIntent::Add(new.clone()).resolve(&s),
            vec![WorkspaceChange::AddTab {
                tab: new.clone(),
                position: 2
            }]
        );
        assert!(TabIntent::Add(a.clone()).resolve(&s).is_empty());
        assert!(TabIntent::Close(new.id).resolve(&s).is_empty());
        assert_eq!(
            TabIntent::Close(a.id).resolve(&s),
            vec![WorkspaceChange::RemoveTab { tab_id: a.id }]
        );
        let grown = space(vec![a.clone(), b.clone(), new.clone()]);
        let mv = TabIntent::Move {
            dragged: new.id,
            target: a.id,
        };
        assert_eq!(
            mv.resolve(&grown),
            vec![WorkspaceChange::MoveTab {
                tab_id: new.id,
                position: 0
            }]
        );
        assert!(mv.resolve(&s).is_empty());
        let pin = TabIntent::Pin {
            tab: b.id,
            pinned: true,
        };
        assert_eq!(pin.resolve(&s).len(), 2);
        let rename = TabIntent::Rename {
            tab: a.id,
            title: Some("x".into()),
        };
        assert_eq!(rename.resolve(&s).len(), 1);
        assert!(rename.resolve(&space(Vec::new())).is_empty());
    }

    /// A tab of two panes, `1 | 2`, under axis 3.
    fn pane_tab() -> StoredTab {
        let leaf = |id: u64, kind: &str, state: Value| json!({"type": "pane", "id": id, "kind": kind, "state": state});
        StoredTab {
            id: TabId::new(),
            payload: json!({
                "title": null,
                "pinned": false,
                "tree": {"root": {
                    "type": "axis", "id": 3, "axis": "horizontal", "flexes": [0.5, 0.5],
                    "members": [leaf(1, "editor", json!({"path": "/a"})),
                                leaf(2, "terminal", json!({"scrollbackId": "k"}))],
                }},
            }),
            scrollback_keys: vec!["k".into()],
        }
    }

    fn split(tab: TabId, pane: u64, scrollback: &str) -> TabIntent {
        TabIntent::Pane {
            tab,
            intent: TreeIntent::SplitPane {
                pane,
                direction: labonair_layout::pane_group::SplitDirection::Right,
                new_leaf: labonair_layout::snapshot::SerializedPane {
                    kind: labonair_layout::snapshot::leaf_kind::TERMINAL.into(),
                    state: json!({"scrollbackId": scrollback}),
                    label: None,
                },
                balance: false,
            },
        }
    }

    #[test]
    fn a_pane_intent_is_sent_as_such_while_the_server_would_accept_it() {
        let tab = pane_tab();
        let s = space(vec![tab.clone()]);
        let intent = split(tab.id, 2, "new");
        let TabIntent::Pane { intent: tree, .. } = &intent else {
            unreachable!()
        };
        assert_eq!(
            intent.plan(&s),
            Plan::Tree {
                tab: tab.id,
                intent: tree.clone()
            }
        );
        assert_eq!(split(tab.id, 9, "new").plan(&s), Plan::Nothing);
        assert_eq!(intent.plan(&space(Vec::new())), Plan::Nothing);
        let close = |pane| TabIntent::Pane {
            tab: tab.id,
            intent: TreeIntent::ClosePane {
                pane,
                balance: false,
            },
        };
        assert!(matches!(close(1).plan(&s), Plan::Tree { .. }));
    }

    #[test]
    fn a_pane_intent_at_quit_becomes_the_change_the_server_would_commit() {
        let tab = pane_tab();
        let s = space(vec![tab.clone()]);
        let changes = split(tab.id, 2, "new").resolve(&s);
        let [WorkspaceChange::UpdateTab { tab: updated }] = changes.as_slice() else {
            panic!("one update expected, got {changes:?}");
        };
        assert_eq!(updated.id, tab.id);
        let group: PaneGroupSnapshot = serde_json::from_value(updated.payload.clone()).unwrap();
        assert_eq!(group.tree.leaf_count(), 3);
        assert_eq!(
            updated.scrollback_keys,
            vec!["k".to_string(), "new".to_string()]
        );
        assert!(group.tree.active.is_none());
        let single = StoredTab {
            id: TabId::new(),
            payload: json!({"title": null, "pinned": false, "tree": {"root":
                {"type": "pane", "id": 1, "kind": "editor", "state": {}}}}),
            scrollback_keys: Vec::new(),
        };
        let close_last = TabIntent::Pane {
            tab: single.id,
            intent: TreeIntent::ClosePane {
                pane: 1,
                balance: false,
            },
        };
        assert_eq!(
            close_last.resolve(&space(vec![single.clone()])),
            vec![WorkspaceChange::RemoveTab { tab_id: single.id }]
        );
    }

    #[test]
    fn sessions_a_pane_intent_created_end_with_it() {
        let tab = TabId::new();
        assert_eq!(
            split(tab, 2, "new").new_session_keys(),
            vec!["new".to_string()]
        );
        let close = TabIntent::Pane {
            tab,
            intent: TreeIntent::ClosePane {
                pane: 2,
                balance: false,
            },
        };
        assert!(close.new_session_keys().is_empty());
        let added = pane_tab();
        assert_eq!(
            TabIntent::Add(added).new_session_keys(),
            vec!["k".to_string()]
        );
    }

    #[test]
    fn a_newer_leaf_state_replaces_one_that_is_still_waiting() {
        let tab = TabId::new();
        let state = |pane: u64, n: u32| TabIntent::Pane {
            tab,
            intent: TreeIntent::SetLeafState {
                pane,
                state: json!({"n": n}),
            },
        };
        let mut queue = IntentQueue::default();
        queue.push(close(TabId::new()));
        queue.push(state(1, 1));
        queue.push(state(2, 1));
        let first = queue.start();
        assert!(first.is_some());
        queue.push(state(1, 2));
        queue.push(state(1, 3));
        assert_eq!(queue.finished(SendOutcome::Committed), After::Continue);
        assert_eq!(queue.start(), Some(state(2, 1)));
        queue.finished(SendOutcome::Committed);
        assert_eq!(queue.start(), Some(state(1, 3)));
        queue.finished(SendOutcome::Committed);
        assert!(queue.is_empty());
    }

    #[test]
    fn pane_intents_queue_in_order_and_an_identical_one_once() {
        let tab = TabId::new();
        let mut queue = IntentQueue::default();
        queue.push(split(tab, 2, "a"));
        queue.push(split(tab, 2, "a"));
        queue.push(split(tab, 1, "b"));
        assert_eq!(queue.start(), Some(split(tab, 2, "a")));
        assert_eq!(queue.finished(SendOutcome::Committed), After::Continue);
        assert_eq!(queue.start(), Some(split(tab, 1, "b")));
    }

    fn close(id: TabId) -> TabIntent {
        TabIntent::Close(id)
    }

    #[test]
    fn intents_are_sent_one_at_a_time_in_order() {
        let (a, b) = (TabId::new(), TabId::new());
        let mut queue = IntentQueue::default();
        queue.push(close(a));
        queue.push(close(b));
        assert_eq!(queue.start(), Some(close(a)));
        assert_eq!(queue.start(), None);
        assert_eq!(queue.finished(SendOutcome::Committed), After::Continue);
        assert_eq!(queue.start(), Some(close(b)));
        assert_eq!(queue.finished(SendOutcome::Committed), After::Continue);
        assert!(queue.is_empty());
    }

    #[test]
    fn a_repeated_intent_is_queued_once() {
        let id = TabId::new();
        let mut queue = IntentQueue::default();
        queue.push(close(id));
        queue.start();
        queue.push(close(id));
        assert_eq!(queue.finished(SendOutcome::Committed), After::Continue);
        assert!(queue.is_empty());
    }

    #[test]
    fn a_conflict_reloads_and_retries_once_then_reports() {
        let (a, b) = (TabId::new(), TabId::new());
        let mut queue = IntentQueue::default();
        queue.push(close(a));
        queue.push(close(b));
        queue.start();
        assert_eq!(queue.finished(SendOutcome::Conflict), After::Reload);
        assert_eq!(queue.start(), None);
        queue.reloaded();
        assert_eq!(queue.start(), Some(close(a)));
        assert_eq!(queue.finished(SendOutcome::Conflict), After::Report);
        assert_eq!(queue.start(), Some(close(b)));
        assert_eq!(queue.finished(SendOutcome::Failed), After::Report);
        assert!(queue.is_empty());
    }

    #[test]
    fn unsent_intents_are_handed_to_the_quit_path_in_order() {
        let (a, b, c) = (TabId::new(), TabId::new(), TabId::new());
        let mut queue = IntentQueue::default();
        queue.push(close(a));
        queue.push(close(b));
        queue.start();
        queue.finished(SendOutcome::Committed);
        assert_eq!(queue.drain(), vec![close(b)]);
        assert!(queue.is_empty());
        queue.push(close(c));
        assert_eq!(queue.drain(), vec![close(c)]);
        assert!(queue.is_empty());
    }
}
