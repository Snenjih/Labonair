// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Closing panes, tabs and Spaces (ADR 0005): the `pane::Close*`,
//! `tab::Close*` and `space::Close` commands and the queue of closes that wait
//! for the user's answer in the close dialog. Every queued close owns the
//! sender its command waits on; a dropped sender counts as cancelled.

use std::rc::Rc;

use gpui::{Context, Entity, Task, Window};
use labonair_commands::{
    decision_channel, Call, Commands, DecisionReceiver, DecisionSender, Handler,
};
use labonair_commands_core::{
    Access, Actor, CommandContext, CommandDescriptor, CommandError, CommandIcon, CommandId,
    CommandRegistryError, CommandResult, Decision, HostReach, ResultSchema, Scope,
};
use serde_json::{json, Value};

use crate::command_ids;
use crate::command_provider::PANE_CONTEXTS;
use crate::pane::PaneId;
use crate::pane_commands::workspace_gone;
use crate::spaces::SpaceId;
use crate::Workspace;

/// What a close removes. A pane target is never the last pane of its tab:
/// closing that one closes the tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CloseTarget {
    Tab(u64),
    Pane(PaneId),
}

/// A close waiting for the close dialog's answer.
pub(crate) struct PendingClose {
    pub(crate) target: CloseTarget,
    reply: DecisionSender,
}

/// A Space removal waiting for the user's answer in the confirm dialog.
pub(crate) struct PendingSpaceRemoval {
    pub(crate) space: crate::spaces::SpaceId,
    reply: DecisionSender,
}

#[cfg(test)]
impl PendingSpaceRemoval {
    pub(crate) fn new(space: crate::spaces::SpaceId, reply: DecisionSender) -> Self {
        Self { space, reply }
    }
}

#[derive(Clone, Copy)]
enum CloseCommand {
    Pane,
    PaneOthers,
    Tab,
    TabOthers,
    TabLeft,
    TabRight,
    TabClean,
    TabAll,
    TabKind,
    Space,
}

/// What a close command resolved to.
struct ClosePlan {
    targets: Vec<CloseTarget>,
    /// The Space that is left as a whole once its tabs are settled.
    space: Option<SpaceId>,
}

enum Started {
    Done(Value),
    Waiting(Vec<DecisionReceiver>),
}

fn closed(requested: bool) -> Value {
    json!({ "closed": true, "requested": requested })
}

fn closed_result() -> ResultSchema {
    ResultSchema::object([
        ("closed", ResultSchema::boolean()),
        ("requested", ResultSchema::boolean()),
    ])
}

fn close_descriptor(id: CommandId, title: &str, section: &str, scope: Scope) -> CommandDescriptor {
    CommandDescriptor::new(id, title, section)
        .with_icon(CommandIcon::Close)
        .with_access(Access::Destructive)
        .confirms()
        .with_scope(scope)
        .with_result(closed_result())
}

fn space_close_descriptor() -> CommandDescriptor {
    close_descriptor(
        command_ids::SPACE_CLOSE,
        "Space: Remove",
        "Workspace",
        Scope::Space,
    )
    .with_search_terms(&["close space", "delete space"])
    .with_host_reach(HostReach::SpaceContents)
}

fn tab_close_descriptor() -> CommandDescriptor {
    close_descriptor(
        command_ids::TAB_CLOSE,
        "Close Current Tab",
        "Tab Actions",
        Scope::Tab,
    )
    .with_default_binding("cmd-w", None)
}

fn tab_close_others_descriptor() -> CommandDescriptor {
    close_descriptor(
        command_ids::TAB_CLOSE_OTHERS,
        "Close Other Tabs",
        "Layout",
        Scope::Tab,
    )
    .with_host_reach(HostReach::TabSiblings)
}

fn tab_group_close_descriptor(id: CommandId, title: &str) -> CommandDescriptor {
    close_descriptor(id, title, "Layout", Scope::Tab)
        .target_required()
        .without_palette_row()
        .with_host_reach(HostReach::TabSiblings)
}

fn pane_close_descriptor() -> CommandDescriptor {
    close_descriptor(
        command_ids::PANE_CLOSE,
        "Close Active Pane",
        "Layout",
        Scope::Pane,
    )
    .with_contexts(PANE_CONTEXTS)
    .with_default_binding("cmd-shift-w", Some(CommandContext::Pane))
}

fn pane_close_others_descriptor() -> CommandDescriptor {
    close_descriptor(
        command_ids::PANE_CLOSE_OTHERS,
        "Close Other Panes",
        "Layout",
        Scope::Pane,
    )
    .with_host_reach(HostReach::PaneSiblings)
    .with_contexts(PANE_CONTEXTS)
}

/// The descriptors of the commands [`register_commands`] registers.
pub(crate) fn command_descriptors() -> Vec<CommandDescriptor> {
    vec![
        space_close_descriptor(),
        tab_close_descriptor(),
        tab_close_others_descriptor(),
        tab_group_close_descriptor(command_ids::TAB_CLOSE_LEFT, "Close Tabs to Left"),
        tab_group_close_descriptor(command_ids::TAB_CLOSE_RIGHT, "Close Tabs to Right"),
        tab_group_close_descriptor(command_ids::TAB_CLOSE_CLEAN, "Close Clean Tabs"),
        tab_group_close_descriptor(command_ids::TAB_CLOSE_ALL, "Close All Tabs"),
        tab_group_close_descriptor(command_ids::TAB_CLOSE_KIND, "Close Tabs of This Kind"),
        pane_close_descriptor(),
        pane_close_others_descriptor(),
    ]
}

/// Register the close commands.
pub(crate) fn register_commands(
    commands: &mut Commands,
    workspace: &Entity<Workspace>,
) -> Result<(), CommandRegistryError> {
    for (descriptor, command) in [
        (space_close_descriptor(), CloseCommand::Space),
        (tab_close_descriptor(), CloseCommand::Tab),
        (tab_close_others_descriptor(), CloseCommand::TabOthers),
        (
            tab_group_close_descriptor(command_ids::TAB_CLOSE_LEFT, "Close Tabs to Left"),
            CloseCommand::TabLeft,
        ),
        (
            tab_group_close_descriptor(command_ids::TAB_CLOSE_RIGHT, "Close Tabs to Right"),
            CloseCommand::TabRight,
        ),
        (
            tab_group_close_descriptor(command_ids::TAB_CLOSE_CLEAN, "Close Clean Tabs"),
            CloseCommand::TabClean,
        ),
        (
            tab_group_close_descriptor(command_ids::TAB_CLOSE_ALL, "Close All Tabs"),
            CloseCommand::TabAll,
        ),
        (
            tab_group_close_descriptor(command_ids::TAB_CLOSE_KIND, "Close Tabs of This Kind"),
            CloseCommand::TabKind,
        ),
        (pane_close_descriptor(), CloseCommand::Pane),
        (pane_close_others_descriptor(), CloseCommand::PaneOthers),
    ] {
        commands.register(descriptor, close_handler(workspace, command))?;
    }
    Ok(())
}

fn close_handler(workspace: &Entity<Workspace>, command: CloseCommand) -> Handler {
    let workspace = workspace.downgrade();
    Rc::new(move |call, cx| {
        let started = (|| {
            let window = call
                .window
                .ok_or_else(|| CommandError::unavailable("no window available"))?;
            window
                .update(cx, |_, window, cx| {
                    workspace.update(cx, |workspace, cx| {
                        workspace.begin_close(command, &call, window, cx)
                    })
                })
                .map_err(|_| CommandError::unavailable("the window is gone"))?
                .map_err(|_| workspace_gone())?
        })();
        match started {
            Ok(Started::Done(result)) => Task::ready(Ok(result)),
            Ok(Started::Waiting(receivers)) => {
                cx.spawn(async move |_| await_decisions(receivers).await)
            }
            Err(error) => Task::ready(Err(error)),
        }
    })
}

async fn await_decisions(receivers: Vec<DecisionReceiver>) -> CommandResult {
    for receiver in receivers {
        if receiver.await == Decision::Cancelled {
            return Err(CommandError::cancelled());
        }
    }
    Ok(closed(true))
}

fn required<'a>(id: &'a Option<String>, noun: &str) -> Result<&'a str, CommandError> {
    id.as_deref()
        .ok_or_else(|| CommandError::unavailable(format!("the command needs a {noun}")))
}

impl Workspace {
    fn begin_close(
        &mut self,
        command: CloseCommand,
        call: &Call,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Started, CommandError> {
        if matches!(command, CloseCommand::PaneOthers) {
            let (_, pane) = self.pane_with_public_id(required(&call.target.pane, "pane")?, cx)?;
            self.activate_pane(pane, window, cx);
        }
        let plan = self.close_plan(command, call, cx)?;
        let waiting = plan.targets.iter().any(|target| {
            self.pending_close
                .iter()
                .any(|entry| entry.target == *target)
        });
        if waiting || (plan.space.is_some() && self.spaces_ui.pending_removal.is_some()) {
            return Err(CommandError::unavailable(
                "a close of this target is already waiting for an answer",
            ));
        }
        if let Some(space) = plan.space {
            return match (call.actor, call.force) {
                (Actor::Automation, false) => Err(CommandError::confirmation_required(
                    "removing a Space deletes it for every window; repeat with `force`",
                )),
                (Actor::User, false) => {
                    let (reply, receiver) = decision_channel();
                    self.spaces_ui.pending_removal = Some(PendingSpaceRemoval { space, reply });
                    cx.notify();
                    Ok(Started::Waiting(vec![receiver]))
                }
                (_, true) => {
                    self.finish_close_space(space, window, cx);
                    Ok(Started::Done(closed(false)))
                }
            };
        }
        let asks = plan
            .targets
            .iter()
            .any(|target| self.close_target_requires_confirmation(*target, cx));
        match (asks, call.actor, call.force) {
            (true, Actor::Automation, false) => Err(CommandError::confirmation_required(
                "closing this would lose work; repeat with `force` to close without asking",
            )),
            (true, Actor::User, false) => Ok(Started::Waiting(self.queue_closes(
                plan.targets,
                window,
                cx,
            ))),
            _ => {
                for target in plan.targets {
                    self.close_target_now(target, window, cx);
                }
                Ok(Started::Done(closed(false)))
            }
        }
    }

    fn close_plan(
        &self,
        command: CloseCommand,
        call: &Call,
        cx: &gpui::App,
    ) -> Result<ClosePlan, CommandError> {
        let targets_only = |targets| ClosePlan {
            targets,
            space: None,
        };
        match command {
            CloseCommand::Tab => {
                let tab = self.tab_with_public_id(required(&call.target.tab, "tab")?, cx)?;
                let split = self
                    .layouts
                    .get(&tab)
                    .is_some_and(|layout| layout.len() > 1);
                // Without a named target the key closes the focused pane of a
                // split tab first.
                let target = if split && !call.explicit_target {
                    CloseTarget::Pane(self.focused_pane(tab))
                } else {
                    CloseTarget::Tab(tab)
                };
                Ok(targets_only(vec![target]))
            }
            CloseCommand::TabOthers => {
                let keep = self.tab_with_public_id(required(&call.target.tab, "tab")?, cx)?;
                let space = self
                    .tabs
                    .read(cx)
                    .get(keep)
                    .map(|tab| tab.space_id)
                    .ok_or_else(|| CommandError::unavailable("the tab is gone"))?;
                let others = self
                    .tabs
                    .read(cx)
                    .tabs_in_space(space)
                    .into_iter()
                    .filter(|tab| tab.id != keep)
                    .map(|tab| CloseTarget::Tab(tab.id))
                    .collect();
                Ok(targets_only(others))
            }
            CloseCommand::TabLeft
            | CloseCommand::TabRight
            | CloseCommand::TabClean
            | CloseCommand::TabAll
            | CloseCommand::TabKind => {
                let anchor = self.tab_with_public_id(required(&call.target.tab, "tab")?, cx)?;
                let (space, kind) = self
                    .tabs
                    .read(cx)
                    .get(anchor)
                    .map(|tab| (tab.space_id, tab.kind))
                    .ok_or_else(|| CommandError::unavailable("the tab is gone"))?;
                let tabs = self.tabs.read(cx).tabs_in_space(space);
                let index = tabs
                    .iter()
                    .position(|tab| tab.id == anchor)
                    .ok_or_else(|| CommandError::unavailable("the tab is gone"))?;
                let targets: Vec<_> = match command {
                    CloseCommand::TabLeft => tabs.iter().take(index).map(|tab| tab.id).collect(),
                    CloseCommand::TabRight => {
                        tabs.iter().skip(index + 1).map(|tab| tab.id).collect()
                    }
                    CloseCommand::TabClean => tabs
                        .iter()
                        .filter(|tab| !tab.dirty)
                        .map(|tab| tab.id)
                        .collect(),
                    CloseCommand::TabAll => tabs.iter().map(|tab| tab.id).collect(),
                    CloseCommand::TabKind => tabs
                        .iter()
                        .filter(|tab| tab.kind == kind)
                        .map(|tab| tab.id)
                        .collect(),
                    _ => {
                        return Err(CommandError::unavailable(
                            "the close action does not apply to a tab group",
                        ))
                    }
                };
                Ok(targets_only(
                    targets.into_iter().map(CloseTarget::Tab).collect(),
                ))
            }
            CloseCommand::Pane => {
                let (_, pane) =
                    self.pane_with_public_id(required(&call.target.pane, "pane")?, cx)?;
                let target = self
                    .close_target_of_pane(pane)
                    .ok_or_else(|| CommandError::unavailable("the pane is gone"))?;
                Ok(targets_only(vec![target]))
            }
            CloseCommand::PaneOthers => {
                let (_, keep) =
                    self.pane_with_public_id(required(&call.target.pane, "pane")?, cx)?;
                Ok(targets_only(self.other_pane_targets(keep)))
            }
            CloseCommand::Space => {
                let space = self.space_of_call(call, cx)?;
                let tabs = self
                    .tabs
                    .read(cx)
                    .tabs_in_space(space)
                    .into_iter()
                    .map(|tab| CloseTarget::Tab(tab.id))
                    .collect();
                Ok(ClosePlan {
                    targets: tabs,
                    space: Some(space),
                })
            }
        }
    }

    /// The open close dialog's target.
    pub(crate) fn close_prompt(&self) -> Option<CloseTarget> {
        self.pending_close.front().map(|entry| entry.target)
    }

    /// What closing `pane` removes: its tab when it is the last pane.
    pub(crate) fn close_target_of_pane(&self, pane: PaneId) -> Option<CloseTarget> {
        let tab = self.tab_of_pane(pane)?;
        let count = self.layouts.get(&tab).map_or(1, |layout| layout.len());
        Some(if count <= 1 {
            CloseTarget::Tab(tab)
        } else {
            CloseTarget::Pane(pane)
        })
    }

    pub(crate) fn other_pane_targets(&self, keep: PaneId) -> Vec<CloseTarget> {
        let Some(tab) = self.tab_of_pane(keep) else {
            return Vec::new();
        };
        self.tab_pane_ids(tab)
            .into_iter()
            .filter(|pane| *pane != keep)
            .map(CloseTarget::Pane)
            .collect()
    }

    fn close_target_exists(&self, target: CloseTarget, cx: &gpui::App) -> bool {
        match target {
            CloseTarget::Tab(id) => self.tabs.read(cx).get(id).is_some(),
            CloseTarget::Pane(id) => self.tab_of_pane(id).is_some(),
        }
    }

    pub(crate) fn close_target_pending(&self, target: CloseTarget) -> bool {
        self.pending_close
            .iter()
            .any(|entry| entry.target == target)
    }

    pub(crate) fn check_close_target_for_command(
        &self,
        target: CloseTarget,
        cx: &gpui::App,
    ) -> Result<(), CommandError> {
        if self.spaces_ui.pending_removal.is_some() {
            return Err(CommandError::unavailable(
                "a Space removal is already waiting for an answer",
            ));
        }
        if self.close_target_pending(target) {
            return Err(CommandError::unavailable(
                "a close of this target is already waiting for an answer",
            ));
        }
        if !self.close_target_exists(target, cx) {
            return Err(CommandError::unavailable("the close target is gone"));
        }
        Ok(())
    }

    pub(crate) fn close_target_requires_confirmation(
        &self,
        target: CloseTarget,
        cx: &gpui::App,
    ) -> bool {
        match target {
            CloseTarget::Tab(id) => self.close_requires_confirmation(id, cx),
            CloseTarget::Pane(id) => self.pane_close_needs_confirmation(id, cx),
        }
    }

    fn close_target_now(
        &mut self,
        target: CloseTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.close_target_exists(target, cx) {
            return;
        }
        match target {
            CloseTarget::Tab(id) => self.do_close(id, window, cx),
            CloseTarget::Pane(id) => self.do_close_pane(id, window, cx),
        }
    }

    pub(crate) fn close_target_for_command(
        &mut self,
        target: CloseTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), CommandError> {
        self.check_close_target_for_command(target, cx)?;
        self.close_target_now(target, window, cx);
        Ok(())
    }

    pub(crate) fn queue_close_for_command(
        &mut self,
        target: CloseTarget,
        reply: DecisionSender,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), CommandError> {
        self.check_close_target_for_command(target, cx)?;
        self.pending_close.push_back(PendingClose { target, reply });
        self.advance_pending_close(window, cx);
        Ok(())
    }

    /// Close `target`, asking first when it would lose work. A second request
    /// for the target that is being asked about confirms it.
    pub(crate) fn request_close_target(
        &mut self,
        target: CloseTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> DecisionReceiver {
        let (reply, receiver) = decision_channel();
        if self.close_prompt() == Some(target) {
            self.confirm_close(target, window, cx);
            reply.send(Decision::Confirmed);
        } else if self.close_target_requires_confirmation(target, cx) {
            self.pending_close.push_back(PendingClose { target, reply });
            if self.pending_close.len() == 1 {
                window.focus(&self.focus_handle);
                cx.notify();
            }
        } else {
            self.close_target_now(target, window, cx);
            reply.send(Decision::Confirmed);
        }
        receiver
    }

    /// Request closing a tab; editor tabs with unsaved changes and tabs with
    /// a running job ask first.
    pub(crate) fn request_close(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        drop(self.request_close_target(CloseTarget::Tab(id), window, cx));
    }

    /// Close `targets` in order, stopping at each one that asks. The returned
    /// receivers resolve as the closes are answered.
    pub(crate) fn queue_closes(
        &mut self,
        targets: Vec<CloseTarget>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<DecisionReceiver> {
        let receivers = targets
            .into_iter()
            .map(|target| {
                let (reply, receiver) = decision_channel();
                self.pending_close.push_back(PendingClose { target, reply });
                receiver
            })
            .collect();
        self.advance_pending_close(window, cx);
        receivers
    }

    /// Close the queued targets that need no answer; stop at the first that
    /// does and show its dialog. An emptied queue finishes a Space close.
    pub(crate) fn advance_pending_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        while let Some(target) = self.close_prompt() {
            let exists = self.close_target_exists(target, cx);
            if exists && self.close_target_requires_confirmation(target, cx) {
                window.focus(&self.focus_handle);
                cx.notify();
                return;
            }
            let Some(entry) = self.pending_close.pop_front() else {
                break;
            };
            if exists {
                self.close_target_now(target, window, cx);
            }
            entry.reply.send(Decision::Confirmed);
        }
    }

    pub(crate) fn confirm_close(
        &mut self,
        target: CloseTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.close_prompt() != Some(target) {
            return;
        }
        let Some(entry) = self.pending_close.pop_front() else {
            return;
        };
        self.close_target_now(target, window, cx);
        entry.reply.send(Decision::Confirmed);
        self.advance_pending_close(window, cx);
    }

    pub(crate) fn confirm_space_removal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(PendingSpaceRemoval { space, reply }) = self.spaces_ui.pending_removal.take()
        else {
            return;
        };
        self.finish_close_space(space, window, cx);
        reply.send(Decision::Confirmed);
        cx.notify();
    }

    pub(crate) fn cancel_space_removal(&mut self, cx: &mut Context<Self>) {
        if let Some(PendingSpaceRemoval { reply, .. }) = self.spaces_ui.pending_removal.take() {
            reply.send(Decision::Cancelled);
        }
        cx.notify();
    }

    pub(crate) fn cancel_pending_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for entry in self.pending_close.drain(..) {
            entry.reply.send(Decision::Cancelled);
        }
        self.focus_active(window, cx);
        cx.notify();
    }

    /// `target` is closed by something else: its waiting closes are done.
    /// Returns whether any was waiting.
    pub(crate) fn forget_pending_close(&mut self, target: CloseTarget) -> bool {
        let mut forgot = false;
        let mut kept = std::collections::VecDeque::new();
        for entry in self.pending_close.drain(..) {
            if entry.target == target {
                entry.reply.send(Decision::Confirmed);
                forgot = true;
            } else {
                kept.push_back(entry);
            }
        }
        self.pending_close = kept;
        forgot
    }
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;
    use labonair_commands_core::{CommandErrorCode, CommandTarget};
    use serde_json::json;

    use super::*;
    use crate::command_test_support::{
        active_tab, install, on_pane, on_tab, open_ssh, public_id, run, start, tabs,
    };
    use crate::test_fixture::Fixture;

    /// A local editor tab; `dirty` leaves unsaved edits in it. Returns the
    /// tab's key and public id.
    fn open_editor(
        fixture: &Fixture,
        cx: &mut gpui::VisualTestContext,
        name: &str,
        dirty: bool,
    ) -> (u64, String) {
        let file = fixture.root.join(name);
        std::fs::write(&file, "text\n").unwrap();
        let known = fixture.workspace.read_with(cx, |ws, _| ws.editors.len());
        fixture.workspace.update_in(cx, |ws, window, cx| {
            ws.open_file(file.to_string_lossy().into_owned(), false, window, cx)
        });
        fixture.wait(cx, "the editor", |ws, _| ws.editors.len() > known);
        let key = active_tab(fixture, cx);
        if dirty {
            let editor = fixture
                .workspace
                .read_with(cx, |ws, _| ws.editors.get(&key).unwrap().clone());
            fixture.wait(cx, "the file to load", |_, cx| {
                editor.read(cx).path().is_some()
            });
            editor.update(cx, |editor, cx| {
                editor
                    .dispatch_registered_command(labonair_editor::command_ids::DUPLICATE_LINES, cx);
            });
            fixture.wait(cx, "the edit", |_, cx| editor.read(cx).is_dirty());
        }
        let public = tabs(fixture, cx)
            .into_iter()
            .find(|(tab, _)| *tab == key)
            .unwrap()
            .1;
        (key, public)
    }

    fn has_tab(fixture: &Fixture, cx: &mut gpui::VisualTestContext, key: u64) -> bool {
        fixture
            .workspace
            .read_with(cx, |ws, cx| ws.tabs.read(cx).get(key).is_some())
    }

    fn prompt(fixture: &Fixture, cx: &mut gpui::VisualTestContext) -> Option<CloseTarget> {
        fixture.workspace.read_with(cx, |ws, _| ws.close_prompt())
    }

    #[gpui::test]
    fn tab_close_with_a_running_process_waits_for_the_users_decision_confirmed(
        cx: &mut TestAppContext,
    ) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        let (key, public) = open_editor(&fixture, cx, "dirty.txt", true);
        let answer = start(
            cx,
            command_ids::TAB_CLOSE,
            Value::Null,
            Actor::User,
            on_tab(&public),
        );
        cx.run_until_parked();
        assert!(
            answer.borrow().is_none(),
            "the command waits for the dialog"
        );
        assert_eq!(prompt(&fixture, cx), Some(CloseTarget::Tab(key)));
        assert!(has_tab(&fixture, cx, key));

        fixture.workspace.update_in(cx, |ws, window, cx| {
            ws.confirm_close(CloseTarget::Tab(key), window, cx)
        });
        cx.run_until_parked();
        assert_eq!(
            answer.borrow_mut().take().unwrap().unwrap(),
            json!({"closed": true, "requested": true})
        );
        assert!(!has_tab(&fixture, cx, key));
        assert_eq!(prompt(&fixture, cx), None);
    }

    #[gpui::test]
    fn tab_close_with_a_running_process_waits_for_the_users_decision_cancelled(
        cx: &mut TestAppContext,
    ) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        let (key, public) = open_editor(&fixture, cx, "dirty.txt", true);
        let answer = start(
            cx,
            command_ids::TAB_CLOSE,
            Value::Null,
            Actor::User,
            on_tab(&public),
        );
        cx.run_until_parked();
        fixture
            .workspace
            .update_in(cx, |ws, window, cx| ws.cancel_pending_close(window, cx));
        cx.run_until_parked();
        let error = answer.borrow_mut().take().unwrap().unwrap_err();
        assert_eq!(error.code, CommandErrorCode::Cancelled);
        assert!(has_tab(&fixture, cx, key));
        assert_eq!(prompt(&fixture, cx), None);
    }

    #[gpui::test]
    fn tab_close_without_a_confirmation_reason_closes_immediately(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        let (key, public) = open_editor(&fixture, cx, "clean.txt", false);
        let result = run(
            cx,
            command_ids::TAB_CLOSE,
            Value::Null,
            Actor::User,
            on_tab(&public),
        )
        .unwrap();
        assert_eq!(result, json!({"closed": true, "requested": false}));
        assert!(!has_tab(&fixture, cx, key));
    }

    #[gpui::test]
    fn automation_tab_close_without_force_requires_confirmation(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        let (key, public) = open_editor(&fixture, cx, "dirty.txt", true);
        let error = run(
            cx,
            command_ids::TAB_CLOSE,
            Value::Null,
            Actor::Automation,
            on_tab(&public),
        )
        .unwrap_err();
        assert_eq!(error.code, CommandErrorCode::ConfirmationRequired);
        assert!(has_tab(&fixture, cx, key));
        assert_eq!(prompt(&fixture, cx), None);
    }

    #[gpui::test]
    fn automation_tab_close_with_force_closes_without_a_dialog(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        let (key, public) = open_editor(&fixture, cx, "dirty.txt", true);
        let result = run(
            cx,
            command_ids::TAB_CLOSE,
            json!({"force": true}),
            Actor::Automation,
            on_tab(&public),
        )
        .unwrap();
        assert_eq!(result, json!({"closed": true, "requested": false}));
        assert!(!has_tab(&fixture, cx, key));
        assert_eq!(prompt(&fixture, cx), None);
    }

    #[gpui::test]
    fn a_second_close_of_a_pending_target_is_unavailable(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        let (key, public) = open_editor(&fixture, cx, "dirty.txt", true);
        let first = start(
            cx,
            command_ids::TAB_CLOSE,
            Value::Null,
            Actor::User,
            on_tab(&public),
        );
        cx.run_until_parked();
        let error = run(
            cx,
            command_ids::TAB_CLOSE,
            Value::Null,
            Actor::User,
            on_tab(&public),
        )
        .unwrap_err();
        assert_eq!(error.code, CommandErrorCode::Unavailable);
        assert!(first.borrow().is_none());
        assert_eq!(prompt(&fixture, cx), Some(CloseTarget::Tab(key)));
    }

    #[gpui::test]
    fn a_dismissed_dialog_resolves_as_cancelled(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        let (key, public) = open_editor(&fixture, cx, "dirty.txt", true);
        let answer = start(
            cx,
            command_ids::TAB_CLOSE,
            Value::Null,
            Actor::User,
            on_tab(&public),
        );
        cx.run_until_parked();
        fixture
            .workspace
            .update(cx, |ws, _| ws.pending_close.clear());
        cx.run_until_parked();
        let error = answer.borrow_mut().take().unwrap().unwrap_err();
        assert_eq!(error.code, CommandErrorCode::Cancelled);
        assert!(has_tab(&fixture, cx, key));
    }

    #[gpui::test]
    fn closing_the_last_pane_of_a_tab_closes_the_tab(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        let (key, _) = open_editor(&fixture, cx, "clean.txt", false);
        let pane = fixture
            .workspace
            .update(cx, |ws, _| ws.public_pane_id(ws.focused_pane(key)));
        let result = run(
            cx,
            command_ids::PANE_CLOSE,
            Value::Null,
            Actor::Automation,
            on_pane(&pane),
        )
        .unwrap();
        assert_eq!(result, json!({"closed": true, "requested": false}));
        assert!(!has_tab(&fixture, cx, key));
    }

    #[gpui::test]
    fn tab_close_others_keeps_the_named_tab(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        let (first, first_public) = open_editor(&fixture, cx, "one.txt", false);
        let (second, _) = open_editor(&fixture, cx, "two.txt", false);
        let result = run(
            cx,
            command_ids::TAB_CLOSE_OTHERS,
            Value::Null,
            Actor::Automation,
            on_tab(&first_public),
        )
        .unwrap();
        assert_eq!(result, json!({"closed": true, "requested": false}));
        assert!(has_tab(&fixture, cx, first));
        assert!(!has_tab(&fixture, cx, second));
    }

    #[gpui::test]
    fn tab_close_others_is_denied_when_it_would_close_a_blocked_host(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        let (keep, keep_public) = open_editor(&fixture, cx, "keep.txt", false);
        open_ssh(&fixture, cx, "blocked");
        let before = tabs(&fixture, cx);
        install(&fixture, cx, &["blocked"], &["blocked"]);

        let error = run(
            cx,
            command_ids::TAB_CLOSE_OTHERS,
            Value::Null,
            Actor::Automation,
            on_tab(&keep_public),
        )
        .unwrap_err();

        assert_eq!(error.code, CommandErrorCode::Denied);
        assert_eq!(tabs(&fixture, cx), before);
        assert!(has_tab(&fixture, cx, keep));
    }

    #[gpui::test]
    fn tab_close_left_dispatches_the_registered_group_command(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        let (left, _) = open_editor(&fixture, cx, "left.txt", false);
        let (anchor, anchor_public) = open_editor(&fixture, cx, "anchor.txt", false);
        let (right, _) = open_editor(&fixture, cx, "right.txt", false);

        run(
            cx,
            command_ids::TAB_CLOSE_LEFT,
            Value::Null,
            Actor::User,
            on_tab(&anchor_public),
        )
        .unwrap();

        assert!(!has_tab(&fixture, cx, left));
        assert!(has_tab(&fixture, cx, anchor));
        assert!(has_tab(&fixture, cx, right));
    }

    #[gpui::test]
    fn tab_close_clean_dispatches_and_keeps_dirty_editors(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        let (clean, _) = open_editor(&fixture, cx, "clean.txt", false);
        let (dirty, dirty_public) = open_editor(&fixture, cx, "dirty.txt", true);

        run(
            cx,
            command_ids::TAB_CLOSE_CLEAN,
            Value::Null,
            Actor::User,
            on_tab(&dirty_public),
        )
        .unwrap();

        assert!(!has_tab(&fixture, cx, clean));
        assert!(has_tab(&fixture, cx, dirty));
    }

    #[gpui::test]
    fn pane_close_others_is_denied_for_a_blocked_sibling(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        open_ssh(&fixture, cx, "allowed");
        fixture.workspace.update_in(cx, |ws, window, cx| {
            ws.split_focused(crate::pane::SplitDirection::Right, window, cx)
        });
        fixture.wait(cx, "the second SSH pane", |ws, _| {
            ws.panes.ssh_links().count() == 2
        });
        let (keep, sibling) = fixture.workspace.update(cx, |ws, _| {
            let mut panes = ws.panes.ssh_links().map(|link| link.pane_id);
            (
                panes.next().expect("first SSH pane"),
                panes.next().expect("second SSH pane"),
            )
        });
        fixture.workspace.update(cx, |ws, _| {
            ws.panes
                .ssh_links_mut()
                .find(|link| link.pane_id == sibling)
                .expect("sibling SSH pane")
                .host_id = "blocked".into();
        });
        install(&fixture, cx, &["allowed", "blocked"], &["blocked"]);
        let keep_public = public_id(&fixture, cx, keep);

        let error = run(
            cx,
            command_ids::PANE_CLOSE_OTHERS,
            Value::Null,
            Actor::Automation,
            on_pane(&keep_public),
        )
        .unwrap_err();

        assert_eq!(error.code, CommandErrorCode::Denied);
        assert_eq!(crate::command_test_support::pane_count(&fixture, cx), 2);
    }

    #[gpui::test]
    fn a_user_space_close_waits_for_the_removal_dialog(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        let (key, _) = open_editor(&fixture, cx, "dirty.txt", true);
        let answer = start(
            cx,
            command_ids::SPACE_CLOSE,
            Value::Null,
            Actor::User,
            CommandTarget::default(),
        );
        cx.run_until_parked();
        assert!(
            answer.borrow().is_none(),
            "the command waits for the dialog"
        );
        fixture.workspace.read_with(cx, |ws, _| {
            assert!(ws.spaces_ui.pending_removal.is_some());
            assert_eq!(ws.close_prompt(), None, "one dialog, not one per tab");
        });

        fixture
            .workspace
            .update_in(cx, |ws, _, cx| ws.cancel_space_removal(cx));
        cx.run_until_parked();
        let error = answer.borrow_mut().take().unwrap().unwrap_err();
        assert_eq!(error.code, CommandErrorCode::Cancelled);
        assert!(has_tab(&fixture, cx, key));
        fixture
            .workspace
            .read_with(cx, |ws, _| assert!(ws.spaces_ui.pending_removal.is_none()));
    }

    #[gpui::test]
    fn confirming_the_removal_dialog_removes_the_space(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        let (key, _) = open_editor(&fixture, cx, "dirty.txt", true);
        let answer = start(
            cx,
            command_ids::SPACE_CLOSE,
            Value::Null,
            Actor::User,
            CommandTarget::default(),
        );
        cx.run_until_parked();
        fixture
            .workspace
            .update_in(cx, |ws, window, cx| ws.confirm_space_removal(window, cx));
        cx.run_until_parked();
        assert!(answer.borrow_mut().take().unwrap().is_ok());
        fixture.wait(cx, "the Space to be removed", |ws, cx| {
            ws.tabs.read(cx).get(key).is_none()
        });
    }

    #[gpui::test]
    fn automation_needs_force_to_remove_a_space(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        let error = run(
            cx,
            command_ids::SPACE_CLOSE,
            Value::Null,
            Actor::Automation,
            CommandTarget::default(),
        )
        .unwrap_err();
        assert_eq!(error.code, CommandErrorCode::ConfirmationRequired);
    }

    #[gpui::test]
    fn a_forced_space_close_removes_the_space_without_a_dialog(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        let (key, _) = open_editor(&fixture, cx, "dirty.txt", true);
        let answer = start(
            cx,
            command_ids::SPACE_CLOSE,
            serde_json::json!({"force": true}),
            Actor::User,
            CommandTarget::default(),
        );
        cx.run_until_parked();
        fixture
            .workspace
            .read_with(cx, |ws, _| assert!(ws.spaces_ui.pending_removal.is_none()));
        assert!(answer.borrow_mut().take().unwrap().is_ok());
        fixture.wait(cx, "the Space to be removed", |ws, cx| {
            ws.tabs.read(cx).get(key).is_none()
        });
    }

    #[gpui::test]
    fn space_close_is_denied_when_it_contains_a_blocked_ssh_host(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        open_ssh(&fixture, cx, "blocked");
        install(&fixture, cx, &["blocked"], &["blocked"]);
        let before = tabs(&fixture, cx);

        let error = run(
            cx,
            command_ids::SPACE_CLOSE,
            Value::Null,
            Actor::Automation,
            CommandTarget::default(),
        )
        .unwrap_err();

        assert_eq!(error.code, CommandErrorCode::Denied);
        assert_eq!(tabs(&fixture, cx), before);
    }

    #[test]
    fn the_close_commands_confirm_and_are_destructive() {
        for descriptor in command_descriptors() {
            assert_eq!(descriptor.access, Access::Destructive, "{}", descriptor.id);
            assert!(descriptor.confirms, "{}", descriptor.id);
        }
    }
}
