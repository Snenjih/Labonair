// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! `pane::Split*`: the arguments and policy of a split, the command descriptor and handler, and the split lifecycle that waits for the server's push to open the new pane.

use std::collections::VecDeque;
use std::rc::Rc;

use gpui::{App, Context, Entity, Task, WeakEntity, Window};
use labonair_commands::{Call, Handler};
use labonair_commands_core::{
    Access, Actor, ArgKind, ArgSpec, CommandContext, CommandDescriptor, CommandError, CommandIcon,
    CommandId, CommandResult, Scope,
};
use serde_json::Value;
use tokio::sync::oneshot;

use crate::command_args::{self, PaneLaunch, Program};
use crate::command_exec::check_cwd;
use crate::command_ids;
use crate::command_provider::PANE_CONTEXTS;
use crate::pane::{PaneId, SplitDirection};
use crate::pane_actions::SplitRequest;
use crate::pane_commands::{created_ids, target_pane, workspace_gone, Created};
use crate::Workspace;

/// Validated arguments of `pane::Split*`.
#[derive(Debug, PartialEq)]
struct SplitArgs {
    launch: PaneLaunch,
    /// Share of the new pane in the space it splits.
    ratio: Option<f32>,
}

#[derive(Debug, PartialEq, Eq)]
struct SplitPolicy {
    focus_default: bool,
    user_targeted_action: bool,
}

impl SplitArgs {
    fn parse(args: &Value) -> Result<Self, CommandError> {
        Ok(Self {
            launch: command_args::launch(args)?,
            ratio: command_args::fraction(args, "ratio", 0.9)?,
        })
    }
}

pub(super) fn split_descriptor(id: CommandId) -> CommandDescriptor {
    let primary = if cfg!(target_os = "macos") {
        "cmd-k"
    } else {
        "ctrl-k"
    };
    let (title, bindings): (&str, Vec<(String, CommandContext)>) = match id {
        command_ids::PANE_SPLIT_LEFT => (
            "Split Pane Left",
            vec![(format!("{primary} h"), CommandContext::Pane)],
        ),
        command_ids::PANE_SPLIT_RIGHT => (
            "Split Pane Right",
            vec![
                (format!("{primary} l"), CommandContext::Pane),
                ("cmd-d".to_string(), CommandContext::Terminal),
            ],
        ),
        command_ids::PANE_SPLIT_UP => (
            "Split Pane Up",
            vec![(format!("{primary} k"), CommandContext::Pane)],
        ),
        _ => (
            "Split Pane Down",
            vec![
                (format!("{primary} j"), CommandContext::Pane),
                ("cmd-shift-d".to_string(), CommandContext::Terminal),
            ],
        ),
    };
    let mut descriptor = CommandDescriptor::new(id, title, "Layout").with_contexts(PANE_CONTEXTS);
    for (keystrokes, context) in bindings {
        descriptor = descriptor.with_default_binding(keystrokes, Some(context));
    }
    descriptor = match id {
        command_ids::PANE_SPLIT_RIGHT => descriptor.with_icon(CommandIcon::SplitRight),
        command_ids::PANE_SPLIT_DOWN => descriptor.with_icon(CommandIcon::SplitDown),
        _ => descriptor,
    };
    command_args::with_launch_args(descriptor)
        .with_arg(ArgSpec::optional(
            "ratio",
            ArgKind::Number,
            "Share of the new pane, above 0 and at most 0.9",
        ))
        .with_access(Access::Execute)
        .with_scope(Scope::Pane)
        .with_result(created_ids())
}

pub(crate) struct AwaitedPaneSplit {
    reply: oneshot::Sender<CommandResult>,
    expected_stored_pane: Option<u64>,
    revision: Option<u64>,
    applied: Option<(u64, Option<PaneId>)>,
    local_tab: Option<u64>,
}

pub(super) fn split_handler(workspace: &Entity<Workspace>, direction: SplitDirection) -> Handler {
    let workspace = workspace.downgrade();
    Rc::new(
        move |call, cx| match split(&workspace, direction, &call, cx) {
            Ok(created) => created.into_task(cx),
            Err(error) => Task::ready(Err(error)),
        },
    )
}

fn split(
    workspace: &WeakEntity<Workspace>,
    direction: SplitDirection,
    call: &Call,
    cx: &mut App,
) -> Result<Created, CommandError> {
    let args = SplitArgs::parse(&call.args)?;
    let pane = target_pane(call)?;
    let policy = SplitPolicy {
        focus_default: !call.explicit_target,
        user_targeted_action: call.actor == Actor::User && call.explicit_target,
    };
    let window = call
        .window
        .ok_or_else(|| CommandError::unavailable("no window available"))?;
    window
        .update(cx, |_, window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.split_pane_command(pane, direction, args, policy, window, cx)
            })
        })
        .map_err(|_| CommandError::unavailable("the window is gone"))?
        .map_err(|_| workspace_gone())?
}

impl Workspace {
    fn split_pane_command(
        &mut self,
        pane_id: &str,
        direction: SplitDirection,
        args: SplitArgs,
        policy: SplitPolicy,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Created, CommandError> {
        let (tab, source) = self.pane_with_public_id(pane_id, cx)?;
        let SplitArgs { launch, ratio } = args;
        let wants_terminal = launch.cwd.is_some() || launch.program.is_some();
        if wants_terminal && self.panes.terminal(source).is_none() {
            return Err(CommandError::bad_args(
                "`cwd`, `argv` and `input` need a terminal pane",
            ));
        }
        if self.pane_ssh_host(source).is_some()
            && (launch.cwd.is_some() || matches!(launch.program, Some(Program::Argv(_))))
        {
            return Err(CommandError::unavailable(
                "`cwd` and `argv` are not available for SSH panes",
            ));
        }
        check_cwd(&launch)?;
        let focus = launch.focus.unwrap_or(policy.focus_default);
        let fallback = matches!(direction, SplitDirection::Right | SplitDirection::Down);
        let space = self.tabs.read(cx).get(tab).map(|t| t.space_id);
        if let Some(space) = space.filter(|s| focus && *s != self.spaces.read(cx).active_id()) {
            self.switch_space(space, cx);
        }
        if focus && self.tabs.read(cx).active_id() != tab {
            self.select_tab(tab, window, cx);
        }
        let server_split = policy.user_targeted_action
            && focus
            && ratio.is_none()
            && launch.cwd.is_none()
            && launch.program.is_none()
            && launch.label.is_none();
        if server_split {
            if let Some(shared_tab) = self.server_tab_id(tab, cx) {
                let (reply, receiver) = oneshot::channel();
                self.shared
                    .awaited_pane_splits
                    .entry(shared_tab)
                    .or_default()
                    .push_back(AwaitedPaneSplit {
                        reply,
                        expected_stored_pane: None,
                        revision: None,
                        applied: None,
                        local_tab: None,
                    });
                if let Some(result) = self.split_through_server(source, direction, fallback, cx) {
                    return match result {
                        Ok(()) => Ok(Created::Pending(receiver)),
                        Err((_, message)) => {
                            self.discard_last_pane_split(shared_tab);
                            Err(CommandError::failed(message))
                        }
                    };
                }
                self.discard_last_pane_split(shared_tab);
            }
        }
        let pane = self
            .try_split_pane(
                SplitRequest {
                    source,
                    dir: direction,
                    fallback,
                    ratio,
                    focus,
                },
                Some(&launch),
                window,
                cx,
            )
            .map_err(|problem| CommandError::failed(problem.1))?;
        self.set_pane_label(pane, launch.label, cx);
        Ok(Created::Ready(self.created(tab, pane, cx)))
    }

    fn discard_last_pane_split(&mut self, tab: labonair_workspace_storage::TabId) {
        let Some(queue) = self.shared.awaited_pane_splits.get_mut(&tab) else {
            return;
        };
        queue.pop_back();
        if queue.is_empty() {
            self.shared.awaited_pane_splits.remove(&tab);
        }
    }

    pub(crate) fn expect_pane_split(
        &mut self,
        tab: labonair_workspace_storage::TabId,
        stored_pane: u64,
    ) {
        if let Some(pending) = self
            .shared
            .awaited_pane_splits
            .get_mut(&tab)
            .and_then(VecDeque::front_mut)
        {
            pending.expected_stored_pane = Some(stored_pane);
        }
    }

    pub(crate) fn commit_pane_split(
        &mut self,
        tab: labonair_workspace_storage::TabId,
        revision: u64,
        cx: &mut Context<Self>,
    ) {
        if let Some(pending) = self
            .shared
            .awaited_pane_splits
            .get_mut(&tab)
            .and_then(VecDeque::front_mut)
        {
            pending.revision = Some(revision);
        }
        self.complete_pane_split(tab, cx);
    }

    pub(crate) fn apply_pane_split(
        &mut self,
        shared_tab: labonair_workspace_storage::TabId,
        local_tab: u64,
        revision: u64,
        added: &[(u64, Option<PaneId>)],
        cx: &mut Context<Self>,
    ) {
        let Some(pending) = self
            .shared
            .awaited_pane_splits
            .get_mut(&shared_tab)
            .and_then(VecDeque::front_mut)
        else {
            return;
        };
        let committed = pending
            .revision
            .is_some_and(|expected| revision >= expected);
        let matching = pending.expected_stored_pane.and_then(|expected| {
            added
                .iter()
                .find(|(stored, _)| *stored == expected)
                .map(|(_, pane)| *pane)
        });
        if let Some(pane) = matching {
            pending.applied = Some((revision, pane));
            pending.local_tab = Some(local_tab);
        } else if committed {
            self.fail_pane_split(
                shared_tab,
                CommandError::failed("the split pane could not be opened"),
            );
            return;
        }
        self.complete_pane_split(shared_tab, cx);
    }

    pub(crate) fn fail_pane_split(
        &mut self,
        tab: labonair_workspace_storage::TabId,
        error: CommandError,
    ) {
        let Some(queue) = self.shared.awaited_pane_splits.get_mut(&tab) else {
            return;
        };
        if let Some(pending) = queue.pop_front() {
            let _ = pending.reply.send(Err(error));
        }
        if queue.is_empty() {
            self.shared.awaited_pane_splits.remove(&tab);
        }
    }

    pub(crate) fn fail_all_pane_splits(&mut self, message: &'static str) {
        for (_, pending) in self.shared.awaited_pane_splits.drain() {
            for pending in pending {
                let _ = pending.reply.send(Err(CommandError::unavailable(message)));
            }
        }
    }

    fn complete_pane_split(
        &mut self,
        tab: labonair_workspace_storage::TabId,
        cx: &mut Context<Self>,
    ) {
        let completed = self
            .shared
            .awaited_pane_splits
            .get(&tab)
            .and_then(VecDeque::front)
            .and_then(|pending| {
                let (applied_revision, pane) = pending.applied?;
                let expected_revision = pending.revision?;
                (applied_revision >= expected_revision).then_some((pending.local_tab?, pane))
            });
        let Some((local_tab, pane)) = completed else {
            return;
        };
        let Some(queue) = self.shared.awaited_pane_splits.get_mut(&tab) else {
            return;
        };
        let Some(pending) = queue.pop_front() else {
            return;
        };
        if queue.is_empty() {
            self.shared.awaited_pane_splits.remove(&tab);
        }
        let result = pane.map_or_else(
            || Err(CommandError::failed("the split pane could not be opened")),
            |pane| Ok(self.created(local_tab, pane, cx)),
        );
        let _ = pending.reply.send(result);
    }
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;
    use labonair_commands_core::{Actor, CommandErrorCode, CommandTarget};
    use serde_json::json;

    use super::*;
    use crate::command_test_support::{
        focused_pane, install, on_pane, open_ssh, open_terminal, pane_count, public_id, run,
        two_panes,
    };

    use crate::test_fixture::Fixture;

    #[test]
    fn split_arguments_are_validated() {
        assert_eq!(
            SplitArgs::parse(&json!({"argv": ["top", "-d", "1"], "label": " mon ", "ratio": 0.3})),
            Ok(SplitArgs {
                launch: PaneLaunch {
                    program: Some(Program::Argv(vec!["top".into(), "-d".into(), "1".into()])),
                    label: Some("mon".into()),
                    ..PaneLaunch::default()
                },
                ratio: Some(0.3),
            })
        );
        for bad in [
            json!({"ratio": 1.0}),
            json!({"ratio": 0}),
            json!({"cwd": "relative"}),
        ] {
            let error = SplitArgs::parse(&bad).unwrap_err();
            assert_eq!(error.code, CommandErrorCode::BadArgs, "{bad}");
        }
    }

    #[gpui::test]
    fn pane_split_returns_the_new_ids(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        open_terminal(&fixture, cx);
        let before = focused_pane(&fixture, cx);
        let result = run(
            cx,
            command_ids::PANE_SPLIT_RIGHT,
            Value::Null,
            Actor::User,
            CommandTarget::default(),
        )
        .unwrap();
        assert_eq!(pane_count(&fixture, cx), 2);
        let (space, tab, pane) = fixture.workspace.update(cx, |ws, cx| {
            let created = ws
                .pane_candidates(cx)
                .into_iter()
                .find(|candidate| candidate.pane != before)
                .unwrap();
            (created.space, created.tab, created.id.unwrap())
        });
        assert_eq!(result, json!({"space": space, "tab": tab, "pane": pane}));
        assert_eq!(focused_pane(&fixture, cx), {
            fixture
                .workspace
                .read_with(cx, |ws, cx| ws.pane_with_public_id(&pane, cx).unwrap().1)
        });
    }

    #[gpui::test]
    fn server_pane_split_returns_created_ids_after_the_push(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        open_terminal(&fixture, cx);
        let (local_tab, shared_tab, pane) = fixture.workspace.read_with(cx, |ws, cx| {
            let tab = ws.tabs.read(cx).get(ws.tabs.read(cx).active_id()).unwrap();
            (tab.id, tab.shared_id, ws.active_pane(cx).unwrap().1)
        });
        let stored_pane = 41;
        let (reply, mut receiver) = oneshot::channel();

        fixture.workspace.update(cx, |ws, cx| {
            ws.shared
                .awaited_pane_splits
                .entry(shared_tab)
                .or_default()
                .push_back(AwaitedPaneSplit {
                    reply,
                    expected_stored_pane: None,
                    revision: None,
                    applied: None,
                    local_tab: None,
                });
            ws.expect_pane_split(shared_tab, stored_pane);
            ws.apply_pane_split(shared_tab, local_tab, 8, &[(stored_pane, Some(pane))], cx);
            assert!(receiver.try_recv().is_err());
            ws.commit_pane_split(shared_tab, 8, cx);
        });

        let result = receiver.try_recv().unwrap().unwrap();
        assert_eq!(result.as_object().unwrap().len(), 3);
        assert_eq!(result["pane"], json!(public_id(&fixture, cx, pane)));
        assert!(result["tab"].as_str().is_some());
    }

    #[gpui::test]
    fn pane_split_with_input_on_a_blocked_ssh_host_is_denied(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &["blocked"], &["blocked"]);
        open_ssh(&fixture, cx, "blocked");
        let error = run(
            cx,
            command_ids::PANE_SPLIT_RIGHT,
            json!({"input": "ls\n"}),
            Actor::Automation,
            CommandTarget::default(),
        )
        .unwrap_err();
        assert_eq!(error.code, CommandErrorCode::Denied);
        assert_eq!(pane_count(&fixture, cx), 1);
        assert_eq!(
            fixture
                .workspace
                .read_with(cx, |ws, _| ws.panes.ssh_links().count()),
            1
        );
    }

    #[gpui::test]
    fn pane_split_with_input_on_a_free_ssh_host_succeeds(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &["free"], &[]);
        open_ssh(&fixture, cx, "free");
        let result = run(
            cx,
            command_ids::PANE_SPLIT_RIGHT,
            json!({"input": "ls\n"}),
            Actor::Automation,
            CommandTarget::default(),
        )
        .unwrap();
        assert!(result["pane"].as_str().unwrap().starts_with("pane:"));
        assert_eq!(pane_count(&fixture, cx), 2);
    }

    #[gpui::test]
    fn pane_split_with_argv_on_an_ssh_pane_is_unavailable(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &["free"], &[]);
        open_ssh(&fixture, cx, "free");
        let error = run(
            cx,
            command_ids::PANE_SPLIT_RIGHT,
            json!({"argv": ["top"]}),
            Actor::Automation,
            CommandTarget::default(),
        )
        .unwrap_err();
        assert_eq!(error.code, CommandErrorCode::Unavailable);
        assert_eq!(pane_count(&fixture, cx), 1);
    }

    #[gpui::test]
    fn pane_split_on_a_local_pane_succeeds(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        open_terminal(&fixture, cx);
        let result = run(
            cx,
            command_ids::PANE_SPLIT_DOWN,
            json!({"label": "build"}),
            Actor::Automation,
            CommandTarget::default(),
        )
        .unwrap();
        assert_eq!(pane_count(&fixture, cx), 2);
        let labelled = fixture.workspace.read_with(cx, |ws, cx| {
            ws.pane_candidates(cx)
                .into_iter()
                .find(|candidate| candidate.label.as_deref() == Some("build"))
                .and_then(|candidate| candidate.id)
        });
        assert_eq!(labelled.as_deref(), result["pane"].as_str());
    }

    #[gpui::test]
    fn pane_split_with_an_explicit_target_keeps_focus(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        let (first, second) = two_panes(&fixture, cx);
        let target = public_id(&fixture, cx, second);
        run(
            cx,
            command_ids::PANE_SPLIT_DOWN,
            Value::Null,
            Actor::Automation,
            on_pane(&target),
        )
        .unwrap();
        assert_eq!(pane_count(&fixture, cx), 3);
        assert_eq!(focused_pane(&fixture, cx), first);
    }
}
