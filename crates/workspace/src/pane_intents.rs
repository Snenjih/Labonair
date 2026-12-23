// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Pane actions that go through the server (ADR 0007 decision 3).
//!
//! For a tab the server stores, split, close, resize, reset and move do not
//! change the open tab: they queue a [`TreeIntent`] naming the panes by their
//! stored ids, and the pane views change when the server's push is applied
//! ([`Workspace::apply_remote_tab`]). Every method here answers whether it took
//! the action; when it did not (a tab only this window has, a pane that is not
//! stored yet, a kind whose view needs a connection prompt, no server) the
//! caller changes the tab directly as before.

use gpui::{App, Context};
use labonair_layout::snapshot::SerializedPane;
use labonair_layout::tree_intent::TreeIntent;
use labonair_layout::tree_sync::{resize_intents, stored_id};
use labonair_workspace_storage::TabId;

use crate::pane::{PaneId, SplitDirection};
use crate::pane_kind::PaneKind;
use crate::pane_ops::DropZone;
use crate::session_v3::{HostKind, PaneSessionKind, PaneSessionSnapshot, PaneState};
use crate::tab_intents::TabIntent;
use crate::Workspace;

/// Where focus goes when the push of this window's own pane action arrives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PushFocus {
    Pane(PaneId),
    /// The leaf the push adds.
    NewLeaf,
}

impl Workspace {
    /// The stored id of `pane`: only a pane the server has stored can be
    /// named in an intent.
    pub(crate) fn stored_pane(&self, tab: u64, pane: PaneId) -> Option<u64> {
        let sync = self.shared.panes.get(&tab)?;
        stored_id(&sync.map, &sync.tree, pane)
    }

    /// The server's id of `tab` when pane actions on it go through the
    /// server: it stores the tab and every pane of the tab (a pane only this
    /// window has would be lost when the push is applied).
    fn pane_intent_tab(&self, tab: u64, cx: &App) -> Option<TabId> {
        let shared = self.server_tab_id(tab, cx)?;
        let layout = self.layouts.get(&tab)?;
        layout
            .leaves()
            .into_iter()
            .all(|pane| self.stored_pane(tab, pane).is_some())
            .then_some(shared)
    }

    fn queue_pane_intent(
        &mut self,
        tab: u64,
        shared: TabId,
        intent: TreeIntent,
        focus: PushFocus,
        cx: &mut Context<Self>,
    ) {
        self.shared.pane_focus_after_push.insert(tab, focus);
        self.submit_tab_intent(
            TabIntent::Pane {
                tab: shared,
                intent,
            },
            cx,
        );
    }

    /// Split `source` through the server. `None`: not applicable (the caller
    /// splits directly); `Some(Err)`: refused, with the notification text.
    pub(crate) fn split_through_server(
        &mut self,
        source: PaneId,
        dir: SplitDirection,
        fallback: bool,
        cx: &mut Context<Self>,
    ) -> Option<Result<(), (&'static str, String)>> {
        let tab = self.tab_of_pane(source)?;
        let shared = self.pane_intent_tab(tab, cx)?;
        let stored = self.stored_pane(tab, source)?;
        let kind = self.pane_kind(source, cx);
        // SSH and SFTP panes open their own connection (with prompts) when
        // they are created: they stay direct.
        let is_ssh = self.panes.ssh(source).is_some();
        if !matches!(kind, PaneKind::Terminal | PaneKind::Editor) || is_ssh {
            return None;
        }
        let before = self.layouts.get(&tab)?.clone();
        // A dry run decides whether there is room, which edge fits and how
        // the sizes settle.
        let (plain, used) = match self.plan_split(tab, source, dir, fallback, 0, cx) {
            Ok(planned) => planned,
            Err(refused) => return Some(Err(refused)),
        };
        let balance = self.effective_balance(&before, &plain, Some(source), cx);
        let new_leaf = match kind {
            PaneKind::Terminal => match self.new_terminal_leaf(source, cx) {
                Some(leaf) => leaf,
                None => {
                    return Some(Err((
                        "Pane could not be split",
                        "The shell could not be started.".to_string(),
                    )))
                }
            },
            _ => self.editor_leaf_to_clone(tab, source, cx)?,
        };
        let intent = TreeIntent::SplitPane {
            pane: stored,
            direction: used,
            new_leaf,
            balance,
        };
        self.queue_pane_intent(tab, shared, intent, PushFocus::NewLeaf, cx);
        Some(Ok(()))
    }

    /// A leaf for a new local shell next to `source`. The shell is started
    /// now and its session waits for the push that adds the leaf.
    fn new_terminal_leaf(
        &mut self,
        source: PaneId,
        cx: &mut Context<Self>,
    ) -> Option<SerializedPane> {
        let cwd = self
            .panes
            .terminal(source)
            .and_then(|entry| entry.view.read(cx).cwd())
            .or_else(|| self.terminal_spawn_cwd(cx));
        let (session_id, handle, scrollback_id) = self.spawn_session(cwd.clone(), None, cx)?;
        let leaf = PaneState::Terminal(PaneSessionSnapshot {
            kind: PaneSessionKind::Local,
            cwd,
            host_id: None,
            scrollback_id: Some(scrollback_id.clone()),
            resume_command: None,
            host_session_id: Some(handle.host_session_id()),
            host_kind: HostKind::Detached,
        })
        .to_wire();
        if leaf.is_some() {
            self.shared
                .sync
                .new_sessions
                .insert(scrollback_id, (session_id, handle));
        }
        leaf
    }

    /// The leaf a split of an editor pane adds: the same file, which the
    /// push then opens as another view of the open document.
    fn editor_leaf_to_clone(&self, tab: u64, source: PaneId, cx: &App) -> Option<SerializedPane> {
        let tab = self.tabs.read(cx).get(tab)?.clone();
        self.pane_state_for_session(&tab, source, cx)?.to_wire()
    }

    /// Close `pane` through the server. `false`: the caller closes it.
    pub(crate) fn close_through_server(
        &mut self,
        tab: u64,
        pane: PaneId,
        preferred: Option<PaneId>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(before) = self.layouts.get(&tab).filter(|l| l.len() > 1).cloned() else {
            return false;
        };
        let (Some(shared), Some(stored)) =
            (self.pane_intent_tab(tab, cx), self.stored_pane(tab, pane))
        else {
            return false;
        };
        let mut after = before.clone();
        let crate::pane::CloseOutcome::Closed { new_active } = after.close_pane(pane) else {
            return false;
        };
        let balance = self.effective_balance(&before, &after, None, cx);
        let focus = preferred.unwrap_or(new_active);
        let intent = TreeIntent::ClosePane {
            pane: stored,
            balance,
        };
        self.queue_pane_intent(tab, shared, intent, PushFocus::Pane(focus), cx);
        true
    }

    /// Move `pane` onto `target` through the server (`Centre` swaps). `false`:
    /// the caller moves it.
    pub(crate) fn move_through_server(
        &mut self,
        tab: u64,
        pane: PaneId,
        target: PaneId,
        edge: DropZone,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(shared) = self.pane_intent_tab(tab, cx) else {
            return false;
        };
        let (Some(stored), Some(stored_target)) =
            (self.stored_pane(tab, pane), self.stored_pane(tab, target))
        else {
            return false;
        };
        let intent = TreeIntent::MovePane {
            pane: stored,
            target: stored_target,
            edge,
        };
        self.queue_pane_intent(tab, shared, intent, PushFocus::Pane(pane), cx);
        true
    }

    /// Send the sizes the user just set (a divider drag ended, a nudge) as
    /// resize intents. The tab already shows them; the push confirms them.
    pub(crate) fn commit_pane_sizes(&mut self, tab: u64, cx: &mut Context<Self>) {
        let Some(shared) = self.pane_intent_tab(tab, cx) else {
            return;
        };
        let (Some(layout), Some(sync)) = (self.layouts.get(&tab), self.shared.panes.get(&tab))
        else {
            return;
        };
        let intents = resize_intents(&layout.group, &sync.map, &sync.tree);
        for intent in intents {
            self.submit_tab_intent(
                TabIntent::Pane {
                    tab: shared,
                    intent,
                },
                cx,
            );
        }
    }

    /// A divider drag ended: send the sizes it left.
    pub(crate) fn commit_pending_resize(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.shared.resize_pending.take() {
            self.commit_pane_sizes(tab, cx);
        }
    }

    /// Reset axis `axis` of `tab` to an even split through the server.
    /// `false`: the caller resets it.
    pub(crate) fn reset_axis_through_server(
        &mut self,
        tab: u64,
        axis: PaneId,
        cx: &mut Context<Self>,
    ) -> bool {
        let (Some(shared), Some(stored)) =
            (self.pane_intent_tab(tab, cx), self.stored_pane(tab, axis))
        else {
            return false;
        };
        self.submit_tab_intent(
            TabIntent::Pane {
                tab: shared,
                intent: TreeIntent::ResetAxis { axis: stored },
            },
            cx,
        );
        true
    }
}
