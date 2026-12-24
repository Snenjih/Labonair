// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Queued cross-Space tab moves.

use crate::tab_intents::{After, Plan, SendOutcome, TabIntent};
use labonair_commands_core::CommandError;
use labonair_terminal_host::client::ClientError;
use labonair_terminal_host::protocol::ErrorKind;

impl crate::Workspace {
    /// Send the next queued action when nothing else is in flight and the
    /// previous commit's push has been applied, so it starts at the newest
    /// revision.
    pub(crate) fn pump_intents(&mut self, cx: &mut gpui::Context<Self>) {
        while self.shared.phase.is_ready()
            && (!self.shared.transition_pending || self.shared.sync.pending_move.is_some())
            && self.shared.pending_join.is_none()
            && !self.shared.sync.busy()
            && !self.shared.sync.pending_apply
        {
            let Some(intent) = self.shared.sync.queue.start() else {
                break;
            };
            let space = self.server_workspace.read(cx).space().cloned();
            if let (
                Some(space),
                TabIntent::Pane {
                    tab,
                    intent: labonair_layout::tree_intent::TreeIntent::SplitPane { .. },
                },
            ) = (space.as_ref(), &intent)
            {
                if let Some(stored_tab) = space.tabs.iter().find(|stored| stored.id == *tab) {
                    let expected_pane = crate::shared_session::tab_group(stored_tab)
                        .and_then(|group| {
                            labonair_layout::tree_sync::tree_ids(&group.tree)
                                .into_iter()
                                .max()
                        })
                        .and_then(|id| id.checked_add(1));
                    if let Some(expected_pane) = expected_pane {
                        self.expect_pane_split(*tab, expected_pane);
                    }
                }
            }
            let plan = space.map_or(Plan::Nothing, |space| intent.plan(&space));
            let task = match plan {
                Plan::Nothing => {
                    self.shared.sync.queue.finished(SendOutcome::Committed);
                    self.discard_unsent_intent(&intent, cx);
                    if matches!(&intent, TabIntent::MoveToSpace { .. }) {
                        self.fail_pending_move(CommandError::no_target("the tab is gone"));
                    }
                    if matches!(intent, TabIntent::Pane { .. }) {
                        self.shared.pane_focus_after_push.clear();
                    }
                    if let TabIntent::Pane {
                        tab,
                        intent: labonair_layout::tree_intent::TreeIntent::SplitPane { .. },
                    } = intent
                    {
                        self.fail_pane_split(tab, CommandError::no_target("the pane is gone"));
                    }
                    continue;
                }
                Plan::Changes(changes) => self
                    .server_workspace
                    .update(cx, |server, cx| server.apply_changes(changes, cx)),
                Plan::Tree { tab, intent } => self
                    .server_workspace
                    .update(cx, |server, cx| server.tree_intent(tab, intent, cx)),
                Plan::MoveToSpace {
                    tab,
                    destination,
                    position,
                } => {
                    let Some(source) = self.shared.base.as_ref().map(|space| space.id) else {
                        self.shared.sync.queue.finished(SendOutcome::Failed);
                        self.fail_pending_move(CommandError::unavailable(
                            "the source Space is no longer held",
                        ));
                        continue;
                    };
                    self.server_workspace.update(cx, |server, cx| {
                        server.move_tab(source, destination, tab, position, cx)
                    })
                }
            };
            self.shared.sync.inflight = true;
            cx.spawn(async move |this, cx| {
                let result = task.await;
                let _ = this.update(cx, |this, cx| this.finish_intent(intent, result, cx));
            })
            .detach();
            return;
        }
        self.complete_pending_move_if_ready(cx);
        if self.shared.sync.queue.is_empty() && self.shared.sync.dirty.get() {
            self.save_session_soon(cx);
        }
    }

    fn finish_intent(
        &mut self,
        intent: TabIntent,
        result: Result<u64, ClientError>,
        cx: &mut gpui::Context<Self>,
    ) {
        self.shared.sync.inflight = false;
        let outcome = match &result {
            Ok(_) => SendOutcome::Committed,
            Err(ClientError::Workspace {
                kind: ErrorKind::WorkspaceConflict,
                ..
            }) => SendOutcome::Conflict,
            Err(_) => SendOutcome::Failed,
        };
        if let Ok(revision) = &result {
            let known = self
                .server_workspace
                .read(cx)
                .space()
                .map_or(0, |space| space.revision);
            self.shared.sync.awaiting = (known < *revision).then_some(*revision);
            if let TabIntent::Pane {
                tab,
                intent: labonair_layout::tree_intent::TreeIntent::SplitPane { .. },
            } = &intent
            {
                self.commit_pane_split(*tab, *revision, cx);
            }
        }
        let move_revision = matches!(&intent, TabIntent::MoveToSpace { .. })
            .then(|| result.as_ref().ok().copied())
            .flatten();
        let failure = result.as_ref().err().map(ToString::to_string);
        match self.shared.sync.queue.finished(outcome) {
            After::Continue => {}
            After::Reload => self
                .server_workspace
                .update(cx, |server, cx| server.resync(cx)),
            After::Report => {
                if let TabIntent::Pane {
                    tab,
                    intent: labonair_layout::tree_intent::TreeIntent::SplitPane { .. },
                } = &intent
                {
                    self.fail_pane_split(
                        *tab,
                        CommandError::failed("the pane split could not be committed"),
                    );
                }
                self.report_intent_failure(&intent, failure.unwrap_or_default(), cx);
                if matches!(&intent, TabIntent::MoveToSpace { .. }) {
                    self.fail_pending_move(CommandError::unavailable(
                        "the tab could not be moved to the selected Space",
                    ));
                }
            }
        }
        if let Some(revision) = move_revision {
            if let Some(pending) = &mut self.shared.sync.pending_move {
                pending.source_revision = Some(revision);
            }
            self.complete_pending_move_if_ready(cx);
        }
        self.pump_intents(cx);
        cx.notify();
    }

    pub(super) fn fail_pending_move(&mut self, error: CommandError) {
        if let Some(pending) = self.shared.sync.pending_move.take() {
            pending.resolve(Err(error));
        }
    }

    pub(super) fn complete_pending_move_if_ready(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(pending) = self.shared.sync.pending_move.as_ref() else {
            return;
        };
        let Some(revision) = pending.source_revision else {
            return;
        };
        if self.shared.sync.pending_apply
            || self.shared.sync.busy()
            || !self.shared.sync.queue.is_empty()
        {
            return;
        }
        let held = self
            .server_workspace
            .read(cx)
            .space()
            .map(|space| (space.id, space.revision));
        if !held
            .is_some_and(|(space, current)| space == pending.source_space && current >= revision)
        {
            return;
        }
        let source_local = self
            .spaces
            .read(cx)
            .find_shared(pending.source_space)
            .map(|space| space.id);
        if source_local.is_some_and(|source| {
            self.tabs
                .read(cx)
                .tabs_in_space(source)
                .iter()
                .any(|tab| tab.shared_id == pending.shared_tab)
        }) {
            return;
        }
        let Some(pending) = self.shared.sync.pending_move.take() else {
            return;
        };
        let Some(destination) = self
            .spaces
            .read(cx)
            .get(pending.destination)
            .map(|space| space.id)
        else {
            pending.resolve(Err(CommandError::no_target(
                "the destination Space is gone",
            )));
            return;
        };
        if !self.shared.transition_pending && self.shared.pending_join.is_none() {
            self.switch_space(destination, cx);
        }
        let result = serde_json::json!({"tab": pending.public_tab.clone()});
        pending.resolve(Ok(result));
    }
}
