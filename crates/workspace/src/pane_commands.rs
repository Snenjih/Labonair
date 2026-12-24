// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! `pane::Split*`, `pane::Resize*`, `pane::SendText`, `pane::SendKey`,
//! `pane::SetLabel` and the focus, zoom, move and reset commands of a pane as
//! registered commands (ADR 0005).
//! Descriptors, argument shapes and handlers live here; the dispatcher
//! resolves the pane and checks the SSH host policy before a handler runs.

use std::rc::Rc;

use gpui::{App, Context, Entity, Task, WeakEntity, Window};
use labonair_commands::{Call, Commands, Handler};
use labonair_commands_core::{
    Access, ArgKind, ArgSpec, CommandContext, CommandDescriptor, CommandError, CommandIcon,
    CommandId, CommandRegistryError, CommandResult, ResultSchema, Scope,
};
use serde_json::{json, Value};
use tokio::sync::oneshot;

use crate::command_args::{self, RESIZE_STEP};
use crate::command_ids;
use crate::command_provider::PANE_CONTEXTS;
use crate::pane::{PaneId, SplitDirection};
use crate::pane_split::{split_descriptor, split_handler};
use crate::views::terminal::TerminalView;
use crate::Workspace;

const MAX_LABEL_CHARS: usize = 128;

const SPLITS: [(CommandId, SplitDirection); 4] = [
    (command_ids::PANE_SPLIT_LEFT, SplitDirection::Left),
    (command_ids::PANE_SPLIT_RIGHT, SplitDirection::Right),
    (command_ids::PANE_SPLIT_UP, SplitDirection::Up),
    (command_ids::PANE_SPLIT_DOWN, SplitDirection::Down),
];

const RESIZES: [(CommandId, SplitDirection); 4] = [
    (command_ids::PANE_RESIZE_LEFT, SplitDirection::Left),
    (command_ids::PANE_RESIZE_RIGHT, SplitDirection::Right),
    (command_ids::PANE_RESIZE_UP, SplitDirection::Up),
    (command_ids::PANE_RESIZE_DOWN, SplitDirection::Down),
];

const FOCUS_DIRECTIONS: [(CommandId, SplitDirection); 4] = [
    (command_ids::PANE_FOCUS_LEFT, SplitDirection::Left),
    (command_ids::PANE_FOCUS_RIGHT, SplitDirection::Right),
    (command_ids::PANE_FOCUS_UP, SplitDirection::Up),
    (command_ids::PANE_FOCUS_DOWN, SplitDirection::Down),
];

const MOVES: [(CommandId, SplitDirection); 4] = [
    (command_ids::PANE_MOVE_LEFT, SplitDirection::Left),
    (command_ids::PANE_MOVE_RIGHT, SplitDirection::Right),
    (command_ids::PANE_MOVE_UP, SplitDirection::Up),
    (command_ids::PANE_MOVE_DOWN, SplitDirection::Down),
];

/// Validated arguments of `pane::Resize*`.
#[derive(Debug, PartialEq)]
struct ResizeArgs {
    amount: Option<f32>,
}

impl ResizeArgs {
    fn parse(args: &Value) -> Result<Self, CommandError> {
        Ok(Self {
            amount: command_args::fraction(args, "amount", 1.0)?,
        })
    }
}

pub(crate) fn created_ids() -> ResultSchema {
    ResultSchema::object([
        ("space", ResultSchema::any()),
        ("tab", ResultSchema::string()),
        ("pane", ResultSchema::string()),
    ])
}

fn resize_descriptor(id: CommandId) -> CommandDescriptor {
    let (title, binding) = match id {
        command_ids::PANE_RESIZE_LEFT => ("Move Divider Left", "ctrl-alt-shift-h"),
        command_ids::PANE_RESIZE_RIGHT => ("Move Divider Right", "ctrl-alt-shift-l"),
        command_ids::PANE_RESIZE_UP => ("Move Divider Up", "ctrl-alt-shift-k"),
        _ => ("Move Divider Down", "ctrl-alt-shift-j"),
    };
    CommandDescriptor::new(id, title, "Layout")
        .with_contexts(PANE_CONTEXTS)
        .with_default_binding(binding, Some(CommandContext::Pane))
        .with_arg(ArgSpec::optional(
            "amount",
            ArgKind::Number,
            "Fraction of the split, above 0 and at most 1 (default 0.05)",
        ))
        .with_access(Access::Change)
        .with_scope(Scope::Pane)
        .with_result(ResultSchema::object([("moved", ResultSchema::boolean())]))
}

fn send_text_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(command_ids::PANE_SEND_TEXT, "Send Text to Pane", "Layout")
        .with_contexts(PANE_CONTEXTS)
        .with_arg(ArgSpec::required(
            "text",
            ArgKind::String,
            "Text written verbatim to the terminal",
        ))
        .with_access(Access::Execute)
        .with_scope(Scope::Terminal)
        .with_result(ResultSchema::none())
}

fn send_key_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(command_ids::PANE_SEND_KEY, "Send Key to Pane", "Layout")
        .with_contexts(PANE_CONTEXTS)
        .with_arg(ArgSpec::required(
            "key",
            ArgKind::String,
            "One keystroke, for example `ctrl-c` or `enter`",
        ))
        .with_access(Access::Execute)
        .with_scope(Scope::Terminal)
        .with_result(ResultSchema::none())
}

fn set_label_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(command_ids::PANE_SET_LABEL, "Set Pane Label", "Layout")
        .with_contexts(PANE_CONTEXTS)
        .without_palette_row()
        .with_arg(ArgSpec::optional(
            "label",
            ArgKind::String,
            "Pane label, at most 128 characters; absent, null or empty removes it",
        ))
        .with_access(Access::Change)
        .with_scope(Scope::Pane)
        .with_result(ResultSchema::object([("pane", ResultSchema::string())]))
}

fn pane_ref() -> ResultSchema {
    ResultSchema::object([("pane", ResultSchema::string())])
}

fn focus_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(command_ids::PANE_FOCUS, "Focus Pane", "Layout")
        .with_contexts(PANE_CONTEXTS)
        .without_palette_row()
        .target_required()
        .with_access(Access::Change)
        .with_scope(Scope::Pane)
        .with_result(pane_ref())
}

fn zoom_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(command_ids::PANE_ZOOM, "Zoom Pane", "Layout")
        .with_contexts(PANE_CONTEXTS)
        .without_palette_row()
        .target_required()
        .with_arg(ArgSpec::optional(
            "on",
            ArgKind::Boolean,
            "Set the zoom on or off; absent toggles it",
        ))
        .with_access(Access::Change)
        .with_scope(Scope::Pane)
        .with_result(pane_ref())
}

fn toggle_zoom_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(command_ids::PANE_TOGGLE_ZOOM, "Toggle Pane Zoom", "Layout")
        .with_contexts(PANE_CONTEXTS)
        .with_default_binding("cmd-shift-enter", Some(CommandContext::Pane))
        .with_access(Access::Change)
        .with_scope(Scope::Pane)
        .with_result(pane_ref())
}

fn focus_cycle_descriptor(id: CommandId) -> CommandDescriptor {
    let (title, binding) = if id == command_ids::PANE_FOCUS_NEXT {
        ("Focus Next Pane", "cmd-]")
    } else {
        ("Focus Previous Pane", "cmd-[")
    };
    CommandDescriptor::new(id, title, "Layout")
        .with_default_binding(binding, None)
        .with_icon(CommandIcon::ChevronRight)
        .with_access(Access::Change)
        .with_scope(Scope::Pane)
        .with_result(pane_ref())
}

fn focus_direction_descriptor(id: CommandId) -> CommandDescriptor {
    let (title, binding) = match id {
        command_ids::PANE_FOCUS_LEFT => ("Focus Pane Left", "alt-h"),
        command_ids::PANE_FOCUS_RIGHT => ("Focus Pane Right", "alt-l"),
        command_ids::PANE_FOCUS_UP => ("Focus Pane Up", "alt-k"),
        _ => ("Focus Pane Down", "alt-j"),
    };
    CommandDescriptor::new(id, title, "Layout")
        .with_contexts(PANE_CONTEXTS)
        .with_default_binding(binding, Some(CommandContext::Pane))
        .with_access(Access::Change)
        .with_scope(Scope::Pane)
        .with_result(pane_ref())
}

fn move_descriptor(id: CommandId) -> CommandDescriptor {
    let (title, binding) = match id {
        command_ids::PANE_MOVE_LEFT => ("Move Pane Left", "alt-shift-h"),
        command_ids::PANE_MOVE_RIGHT => ("Move Pane Right", "alt-shift-l"),
        command_ids::PANE_MOVE_UP => ("Move Pane Up", "alt-shift-k"),
        _ => ("Move Pane Down", "alt-shift-j"),
    };
    CommandDescriptor::new(id, title, "Layout")
        .with_contexts(PANE_CONTEXTS)
        .with_default_binding(binding, Some(CommandContext::Pane))
        .with_access(Access::Change)
        .with_scope(Scope::Pane)
        .with_result(pane_ref())
}

fn move_to_new_tab_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(
        command_ids::PANE_MOVE_TO_NEW_TAB,
        "Move Pane to New Tab",
        "Layout",
    )
    .with_contexts(PANE_CONTEXTS)
    .with_access(Access::Change)
    .with_scope(Scope::Pane)
    .with_result(pane_ref())
}

fn reset_sizes_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(command_ids::PANE_RESET_SIZES, "Reset Pane Sizes", "Layout")
        .with_contexts(PANE_CONTEXTS)
        .with_access(Access::Change)
        .with_scope(Scope::Pane)
        .with_result(ResultSchema::object([("reset", ResultSchema::boolean())]))
}

/// The descriptors of the commands [`register_commands`] registers.
pub(crate) fn command_descriptors() -> Vec<CommandDescriptor> {
    SPLITS
        .iter()
        .map(|(id, _)| split_descriptor(*id))
        .chain(RESIZES.iter().map(|(id, _)| resize_descriptor(*id)))
        .chain([
            send_text_descriptor(),
            send_key_descriptor(),
            set_label_descriptor(),
            focus_descriptor(),
            zoom_descriptor(),
            toggle_zoom_descriptor(),
            focus_cycle_descriptor(command_ids::PANE_FOCUS_NEXT),
            focus_cycle_descriptor(command_ids::PANE_FOCUS_PREV),
            move_to_new_tab_descriptor(),
            reset_sizes_descriptor(),
        ])
        .chain(
            FOCUS_DIRECTIONS
                .iter()
                .map(|(id, _)| focus_direction_descriptor(*id)),
        )
        .chain(MOVES.iter().map(|(id, _)| move_descriptor(*id)))
        .collect()
}

/// Register the pane commands.
pub(crate) fn register_commands(
    commands: &mut Commands,
    workspace: &Entity<Workspace>,
) -> Result<(), CommandRegistryError> {
    for (id, direction) in SPLITS {
        commands.register(split_descriptor(id), split_handler(workspace, direction))?;
    }
    for (id, direction) in RESIZES {
        commands.register(resize_descriptor(id), resize_handler(workspace, direction))?;
    }
    commands.register(send_text_descriptor(), send_text_handler(workspace))?;
    commands.register(send_key_descriptor(), send_key_handler(workspace))?;
    commands.register(set_label_descriptor(), set_label_handler(workspace))?;
    register_navigation(commands, workspace)
}

fn register_navigation(
    commands: &mut Commands,
    workspace: &Entity<Workspace>,
) -> Result<(), CommandRegistryError> {
    commands.register(
        focus_descriptor(),
        pane_handler(workspace, |workspace, tab, pane, _, window, cx| {
            let space = workspace.tabs.read(cx).get(tab).map(|t| t.space_id);
            if let Some(space) =
                space.filter(|space| *space != workspace.spaces.read(cx).active_id())
            {
                workspace.switch_space(space, cx);
            }
            workspace.activate_pane(pane, window, cx);
            Ok(pane_result(workspace, pane))
        }),
    )?;
    commands.register(
        zoom_descriptor(),
        pane_handler(workspace, |workspace, tab, pane, call, window, cx| {
            let zoomed = workspace.pane_ui.zoom.zoomed(tab) == Some(pane);
            let wanted = match call.args.get("on") {
                None | Some(Value::Null) => !zoomed,
                Some(on) => on
                    .as_bool()
                    .ok_or_else(|| CommandError::bad_args("`on` must be a boolean"))?,
            };
            if wanted != zoomed {
                workspace.toggle_zoom_of(tab, pane, window, cx);
            }
            Ok(pane_result(workspace, pane))
        }),
    )?;
    commands.register(
        toggle_zoom_descriptor(),
        pane_handler(workspace, |workspace, tab, pane, _, window, cx| {
            workspace.toggle_zoom_of(tab, pane, window, cx);
            Ok(pane_result(workspace, pane))
        }),
    )?;
    for (id, forward) in [
        (command_ids::PANE_FOCUS_NEXT, true),
        (command_ids::PANE_FOCUS_PREV, false),
    ] {
        commands.register(
            focus_cycle_descriptor(id),
            pane_handler(workspace, move |workspace, tab, pane, _, window, cx| {
                workspace.focus_pane_cycle(tab, pane, forward, window, cx);
                Ok(pane_result(workspace, pane))
            }),
        )?;
    }
    for (id, direction) in FOCUS_DIRECTIONS {
        commands.register(
            focus_direction_descriptor(id),
            pane_handler(workspace, move |workspace, tab, pane, _, window, cx| {
                workspace.focus_pane_dir(tab, pane, direction, window, cx);
                Ok(pane_result(workspace, pane))
            }),
        )?;
    }
    for (id, direction) in MOVES {
        commands.register(
            move_descriptor(id),
            pane_handler(workspace, move |workspace, tab, pane, _, window, cx| {
                workspace.move_pane_dir(tab, pane, direction, window, cx);
                Ok(pane_result(workspace, pane))
            }),
        )?;
    }
    commands.register(
        move_to_new_tab_descriptor(),
        pane_handler(workspace, |workspace, _, pane, _, window, cx| {
            workspace.detach_pane_to_new_tab(pane, window, cx);
            Ok(pane_result(workspace, pane))
        }),
    )?;
    commands.register(
        reset_sizes_descriptor(),
        pane_handler(workspace, |workspace, tab, _, _, _, cx| {
            let reset = workspace.reset_pane_sizes_of(tab, cx);
            Ok(json!({ "reset": reset }))
        }),
    )
}

fn pane_result(workspace: &mut Workspace, pane: PaneId) -> Value {
    json!({ "pane": workspace.public_pane_id(pane) })
}

/// A handler that acts on the resolved pane of the call with the window.
fn pane_handler<F>(workspace: &Entity<Workspace>, action: F) -> Handler
where
    F: Fn(
            &mut Workspace,
            u64,
            PaneId,
            &Call,
            &mut Window,
            &mut Context<Workspace>,
        ) -> CommandResult
        + 'static,
{
    let workspace = workspace.downgrade();
    Rc::new(move |call, cx| Task::ready(on_pane(&workspace, &action, &call, cx)))
}

fn on_pane<F>(
    workspace: &WeakEntity<Workspace>,
    action: &F,
    call: &Call,
    cx: &mut App,
) -> CommandResult
where
    F: Fn(
        &mut Workspace,
        u64,
        PaneId,
        &Call,
        &mut Window,
        &mut Context<Workspace>,
    ) -> CommandResult,
{
    let pane_id = target_pane(call)?;
    let window = call
        .window
        .ok_or_else(|| CommandError::unavailable("no window available"))?;
    window
        .update(cx, |_, window, cx| {
            workspace.update(cx, |workspace, cx| {
                let (tab, pane) = workspace.pane_with_public_id(pane_id, cx)?;
                action(workspace, tab, pane, call, window, cx)
            })
        })
        .map_err(|_| CommandError::unavailable("the window is gone"))?
        .map_err(|_| workspace_gone())?
}

pub(crate) fn target_pane(call: &Call) -> Result<&str, CommandError> {
    call.target
        .pane
        .as_deref()
        .ok_or_else(|| CommandError::unavailable("the command needs a pane"))
}

/// What a command that adds something yields: the ids now, or once the
/// server's push has opened it.
pub(crate) enum Created {
    Ready(Value),
    Pending(oneshot::Receiver<CommandResult>),
}

impl Created {
    pub(crate) fn into_task(self, cx: &mut App) -> Task<CommandResult> {
        match self {
            Self::Ready(ids) => Task::ready(Ok(ids)),
            Self::Pending(receiver) => cx.spawn(async move |_| {
                receiver.await.unwrap_or_else(|_| {
                    Err(CommandError::unavailable(
                        "the workspace closed before the answer was ready",
                    ))
                })
            }),
        }
    }
}

pub(crate) fn workspace_gone() -> CommandError {
    CommandError::unavailable("the workspace is gone")
}

/// A handler that runs `action` on the workspace with the window of the call.
pub(crate) fn window_handler<F>(workspace: &Entity<Workspace>, action: F) -> Handler
where
    F: Fn(&mut Workspace, &Call, &mut Window, &mut Context<Workspace>) -> CommandResult + 'static,
{
    let workspace = workspace.downgrade();
    Rc::new(move |call, cx| {
        let result = (|| {
            let window = call
                .window
                .ok_or_else(|| CommandError::unavailable("no window available"))?;
            window
                .update(cx, |_, window, cx| {
                    workspace.update(cx, |workspace, cx| action(workspace, &call, window, cx))
                })
                .map_err(|_| CommandError::unavailable("the window is gone"))?
                .map_err(|_| workspace_gone())?
        })();
        Task::ready(result)
    })
}

/// A handler that runs `action` on the workspace without a window.
pub(crate) fn workspace_handler<F>(workspace: &Entity<Workspace>, action: F) -> Handler
where
    F: Fn(&mut Workspace, &Call, &mut Context<Workspace>) -> CommandResult + 'static,
{
    let workspace = workspace.downgrade();
    Rc::new(move |call, cx| {
        let result = workspace
            .update(cx, |workspace, cx| action(workspace, &call, cx))
            .map_err(|_| workspace_gone())
            .and_then(|result| result);
        Task::ready(result)
    })
}

fn resize_handler(workspace: &Entity<Workspace>, direction: SplitDirection) -> Handler {
    let workspace = workspace.downgrade();
    Rc::new(move |call, cx| Task::ready(resize(&workspace, direction, &call, cx)))
}

fn resize(
    workspace: &WeakEntity<Workspace>,
    direction: SplitDirection,
    call: &Call,
    cx: &mut App,
) -> CommandResult {
    let args = ResizeArgs::parse(&call.args)?;
    let pane = target_pane(call)?;
    workspace
        .update(cx, |workspace, cx| {
            workspace.resize_pane_command(pane, direction, args.amount, cx)
        })
        .map_err(|_| workspace_gone())?
}

fn required_text<'a>(args: &'a Value, name: &str) -> Result<&'a str, CommandError> {
    args.get(name)
        .and_then(Value::as_str)
        .ok_or_else(|| CommandError::bad_args(format!("missing argument `{name}`")))
}

fn send_text_handler(workspace: &Entity<Workspace>) -> Handler {
    let workspace = workspace.downgrade();
    Rc::new(move |call, cx| Task::ready(send_text(&workspace, &call, cx)))
}

fn send_text(workspace: &WeakEntity<Workspace>, call: &Call, cx: &mut App) -> CommandResult {
    let text = required_text(&call.args, "text")?;
    let pane = target_pane(call)?;
    workspace
        .update(cx, |workspace, cx| {
            workspace.send_text_command(pane, text, cx)
        })
        .map_err(|_| workspace_gone())?
}

fn send_key_handler(workspace: &Entity<Workspace>) -> Handler {
    let workspace = workspace.downgrade();
    Rc::new(move |call, cx| Task::ready(send_key(&workspace, &call, cx)))
}

fn send_key(workspace: &WeakEntity<Workspace>, call: &Call, cx: &mut App) -> CommandResult {
    let key = required_text(&call.args, "key")?;
    let keystroke =
        gpui::Keystroke::parse(key).map_err(|error| CommandError::bad_args(error.to_string()))?;
    let pane = target_pane(call)?;
    workspace
        .update(cx, |workspace, cx| {
            workspace.send_key_command(pane, &keystroke, cx)
        })
        .map_err(|_| workspace_gone())?
}

fn set_label_handler(workspace: &Entity<Workspace>) -> Handler {
    let workspace = workspace.downgrade();
    Rc::new(move |call, cx| Task::ready(set_label(&workspace, &call, cx)))
}

fn set_label(workspace: &WeakEntity<Workspace>, call: &Call, cx: &mut App) -> CommandResult {
    let label = match call.args.get("label").and_then(Value::as_str) {
        Some(label) => command_args::pane_label(label)?,
        None => None,
    };
    if label
        .as_deref()
        .is_some_and(|label| label.chars().count() > MAX_LABEL_CHARS)
    {
        return Err(CommandError::bad_args(format!(
            "a label has at most {MAX_LABEL_CHARS} characters"
        )));
    }
    let pane = target_pane(call)?;
    workspace
        .update(cx, |workspace, cx| {
            workspace.set_label_command(pane, label, cx)
        })
        .map_err(|_| workspace_gone())?
}

impl Workspace {
    fn terminal_with_public_id(
        &self,
        pane_id: &str,
        cx: &App,
    ) -> Result<Entity<TerminalView>, CommandError> {
        let (_, pane) = self.pane_with_public_id(pane_id, cx)?;
        self.panes
            .terminal(pane)
            .map(|entry| entry.view.clone())
            .ok_or_else(|| CommandError::unavailable("the pane is not a terminal"))
    }

    fn send_text_command(
        &mut self,
        pane_id: &str,
        text: &str,
        cx: &mut Context<Self>,
    ) -> CommandResult {
        let view = self.terminal_with_public_id(pane_id, cx)?;
        view.update(cx, |view, cx| view.send_text(text, cx));
        Ok(Value::Null)
    }

    fn send_key_command(
        &mut self,
        pane_id: &str,
        keystroke: &gpui::Keystroke,
        cx: &mut Context<Self>,
    ) -> CommandResult {
        let view = self.terminal_with_public_id(pane_id, cx)?;
        if view.update(cx, |view, cx| view.process_keystroke(keystroke, cx)) {
            Ok(Value::Null)
        } else {
            Err(CommandError::bad_args(format!(
                "`{keystroke}` has no terminal encoding"
            )))
        }
    }

    fn set_label_command(
        &mut self,
        pane_id: &str,
        label: Option<String>,
        cx: &mut Context<Self>,
    ) -> CommandResult {
        let (_, pane) = self.pane_with_public_id(pane_id, cx)?;
        self.set_pane_label(pane, label, cx);
        Ok(json!({ "pane": self.public_pane_id(pane) }))
    }

    fn resize_pane_command(
        &mut self,
        pane_id: &str,
        direction: SplitDirection,
        amount: Option<f32>,
        cx: &mut Context<Self>,
    ) -> CommandResult {
        let (tab, pane) = self.pane_with_public_id(pane_id, cx)?;
        let step = amount.unwrap_or(RESIZE_STEP);
        let delta = match direction {
            SplitDirection::Left | SplitDirection::Up => -step,
            SplitDirection::Right | SplitDirection::Down => step,
        };
        let moved = self
            .layouts
            .get_mut(&tab)
            .is_some_and(|layout| layout.nudge(pane, direction.axis(), delta));
        if moved {
            self.save_session_soon(cx);
            cx.notify();
        }
        Ok(json!({ "moved": moved }))
    }
}

#[cfg(test)]
mod tests {
    use gpui::{TestAppContext, VisualTestContext};
    use labonair_commands_core::{Actor, CommandErrorCode, CommandTarget};
    use serde_json::json;

    use super::*;
    use crate::command_test_support::{
        focused_pane, install, on_pane, open_ssh, open_terminal, public_id, run, two_panes,
    };
    use crate::pane::PaneId;
    use crate::test_fixture::Fixture;

    #[test]
    fn resize_arguments_are_validated() {
        assert_eq!(
            ResizeArgs::parse(&json!({"amount": 0})).unwrap_err().code,
            CommandErrorCode::BadArgs
        );
        assert_eq!(
            ResizeArgs::parse(&json!({})),
            Ok(ResizeArgs { amount: None })
        );
    }

    #[gpui::test]
    fn pane_resize_without_a_neighbour_reports_not_moved(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        open_terminal(&fixture, cx);
        let result = run(
            cx,
            command_ids::PANE_RESIZE_RIGHT,
            Value::Null,
            Actor::User,
            CommandTarget::default(),
        )
        .unwrap();
        assert_eq!(result, json!({"moved": false}));
    }

    #[gpui::test]
    fn pane_resize_with_an_explicit_target_keeps_focus(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        let (first, second) = two_panes(&fixture, cx);
        let target = public_id(&fixture, cx, second);
        let result = run(
            cx,
            command_ids::PANE_RESIZE_LEFT,
            json!({"amount": 0.1}),
            Actor::Automation,
            on_pane(&target),
        )
        .unwrap();
        assert_eq!(result, json!({"moved": true}));
        assert_eq!(focused_pane(&fixture, cx), first);
    }
    fn label_of(fixture: &Fixture, cx: &mut VisualTestContext, pane: &str) -> Option<String> {
        fixture.workspace.read_with(cx, |ws, cx| {
            ws.pane_candidates(cx)
                .into_iter()
                .find(|candidate| candidate.id.as_deref() == Some(pane))
                .and_then(|candidate| candidate.label)
        })
    }

    #[gpui::test]
    fn pane_send_text_to_a_blocked_host_is_denied(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &["blocked"], &["blocked"]);
        open_ssh(&fixture, cx, "blocked");
        let error = run(
            cx,
            command_ids::PANE_SEND_TEXT,
            json!({"text": "ls\n"}),
            Actor::Automation,
            CommandTarget::default(),
        )
        .unwrap_err();
        assert_eq!(error.code, CommandErrorCode::Denied);
    }

    #[gpui::test]
    fn pane_send_text_to_a_local_pane_succeeds(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        open_terminal(&fixture, cx);
        let result = run(
            cx,
            command_ids::PANE_SEND_TEXT,
            json!({"text": "echo hi\n"}),
            Actor::Automation,
            CommandTarget::default(),
        )
        .unwrap();
        assert_eq!(result, Value::Null);
        let result = run(
            cx,
            command_ids::PANE_SEND_KEY,
            json!({"key": "ctrl-c"}),
            Actor::Automation,
            CommandTarget::default(),
        )
        .unwrap();
        assert_eq!(result, Value::Null);
    }

    #[gpui::test]
    fn pane_send_text_to_an_editor_pane_is_unavailable(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        fixture
            .workspace
            .update_in(cx, |ws, window, cx| ws.new_editor_tab(window, cx));
        let error = run(
            cx,
            command_ids::PANE_SEND_TEXT,
            json!({"text": "ls\n"}),
            Actor::Automation,
            CommandTarget::default(),
        )
        .unwrap_err();
        assert_eq!(error.code, CommandErrorCode::Unavailable);
    }

    #[gpui::test]
    fn pane_send_key_with_an_unknown_key_is_bad_args(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        open_terminal(&fixture, cx);
        let error = run(
            cx,
            command_ids::PANE_SEND_KEY,
            json!({"key": "not a keystroke"}),
            Actor::Automation,
            CommandTarget::default(),
        )
        .unwrap_err();
        assert_eq!(error.code, CommandErrorCode::BadArgs);
    }

    #[gpui::test]
    fn pane_set_label_with_null_clears_the_label(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        open_terminal(&fixture, cx);
        let pane = run(
            cx,
            command_ids::PANE_SET_LABEL,
            json!({"label": "build"}),
            Actor::Automation,
            CommandTarget::default(),
        )
        .unwrap()["pane"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_eq!(label_of(&fixture, cx, &pane).as_deref(), Some("build"));
        let cleared = run(
            cx,
            command_ids::PANE_SET_LABEL,
            json!({"label": null}),
            Actor::Automation,
            CommandTarget::default(),
        )
        .unwrap();
        assert_eq!(cleared, json!({"pane": pane}));
        assert_eq!(label_of(&fixture, cx, &pane), None);
    }

    #[gpui::test]
    fn pane_set_label_longer_than_128_is_bad_args(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        open_terminal(&fixture, cx);
        let error = run(
            cx,
            command_ids::PANE_SET_LABEL,
            json!({"label": "x".repeat(129)}),
            Actor::Automation,
            CommandTarget::default(),
        )
        .unwrap_err();
        assert_eq!(error.code, CommandErrorCode::BadArgs);
    }

    fn leaves_of(fixture: &Fixture, cx: &mut VisualTestContext, pane: PaneId) -> Vec<PaneId> {
        fixture.workspace.read_with(cx, |ws, _| {
            let tab = ws.tab_of_pane(pane).unwrap();
            ws.layouts[&tab].leaves()
        })
    }

    fn zoomed(fixture: &Fixture, cx: &mut VisualTestContext, pane: PaneId) -> bool {
        fixture.workspace.read_with(cx, |ws, _| {
            let tab = ws.tab_of_pane(pane).unwrap();
            ws.pane_ui.zoom.zoomed(tab) == Some(pane)
        })
    }

    #[gpui::test]
    fn pane_focus_without_a_target_is_no_target(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        open_terminal(&fixture, cx);
        let error = run(
            cx,
            command_ids::PANE_FOCUS,
            Value::Null,
            Actor::Automation,
            CommandTarget::default(),
        )
        .unwrap_err();
        assert_eq!(error.code, CommandErrorCode::NoTarget);
    }

    #[gpui::test]
    fn pane_focus_with_an_explicit_target_focuses_it(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        let (focused, other) = two_panes(&fixture, cx);
        let target = public_id(&fixture, cx, other);
        let result = run(
            cx,
            command_ids::PANE_FOCUS,
            Value::Null,
            Actor::Automation,
            on_pane(&target),
        )
        .unwrap();
        assert_eq!(result, json!({"pane": target}));
        assert_eq!(focused_pane(&fixture, cx), other);
        assert_ne!(focused, other);
    }

    #[gpui::test]
    fn pane_zoom_with_on_flag_sets_and_clears(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        let (focused, _) = two_panes(&fixture, cx);
        let target = public_id(&fixture, cx, focused);
        for (on, expected) in [(true, true), (true, true), (false, false), (false, false)] {
            let result = run(
                cx,
                command_ids::PANE_ZOOM,
                json!({ "on": on }),
                Actor::Automation,
                on_pane(&target),
            )
            .unwrap();
            assert_eq!(result, json!({"pane": target}));
            assert_eq!(zoomed(&fixture, cx, focused), expected);
        }
    }

    #[gpui::test]
    fn pane_toggle_zoom_flips_the_state(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        let (focused, _) = two_panes(&fixture, cx);
        for expected in [true, false] {
            run(
                cx,
                command_ids::PANE_TOGGLE_ZOOM,
                Value::Null,
                Actor::User,
                CommandTarget::default(),
            )
            .unwrap();
            assert_eq!(zoomed(&fixture, cx, focused), expected);
        }
    }

    #[gpui::test]
    fn pane_move_left_swaps_with_the_left_neighbour(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        let (focused, other) = two_panes(&fixture, cx);
        assert_eq!(leaves_of(&fixture, cx, focused), vec![other, focused]);
        run(
            cx,
            command_ids::PANE_MOVE_LEFT,
            Value::Null,
            Actor::User,
            CommandTarget::default(),
        )
        .unwrap();
        fixture.wait(cx, "the swapped panes", |ws, _| {
            let tab = ws.tab_of_pane(focused).unwrap();
            ws.layouts[&tab].leaves() == vec![focused, other]
        });
    }

    #[gpui::test]
    fn pane_reset_sizes_restores_equal_splits(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        let (focused, _) = two_panes(&fixture, cx);
        let tab = fixture
            .workspace
            .read_with(cx, |ws, _| ws.tab_of_pane(focused).unwrap());
        let flexes = |fixture: &Fixture, cx: &mut VisualTestContext| {
            fixture.workspace.read_with(cx, |ws, _| {
                match ws.layouts[&tab].group.root.as_ref().unwrap() {
                    crate::pane_group::Member::Axis(axis) => axis.flexes.clone(),
                    crate::pane_group::Member::Pane(_) => Vec::new(),
                }
            })
        };
        let even = flexes(&fixture, cx);
        assert_eq!(even, vec![0.5, 0.5]);
        run(
            cx,
            command_ids::PANE_RESIZE_LEFT,
            json!({"amount": 0.1}),
            Actor::User,
            CommandTarget::default(),
        )
        .unwrap();
        assert_ne!(flexes(&fixture, cx), even);
        let reset = |cx: &mut VisualTestContext| {
            run(
                cx,
                command_ids::PANE_RESET_SIZES,
                Value::Null,
                Actor::User,
                CommandTarget::default(),
            )
            .unwrap()
        };
        assert_eq!(reset(cx), json!({"reset": true}));
        assert_eq!(flexes(&fixture, cx), even);
        assert_eq!(reset(cx), json!({"reset": false}));
    }
}
