// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! `pane::Split*`, `pane::Resize*`, `pane::SendText`, `pane::SendKey`,
//! `pane::SetLabel` and the focus, zoom, move and reset commands of a pane as
//! registered commands (ADR 0005).
//! Descriptors, argument shapes and handlers live here; the dispatcher
//! resolves the pane and checks the SSH host policy before a handler runs.

use std::collections::VecDeque;
use std::rc::Rc;

use gpui::{App, Context, Entity, Task, WeakEntity, Window};
use labonair_commands::{Call, Commands, Handler};
use labonair_commands_core::{
    Access, Actor, ArgKind, ArgSpec, CommandContext, CommandDescriptor, CommandError, CommandIcon,
    CommandId, CommandRegistryError, CommandResult, ResultSchema, Scope,
};
use serde_json::{json, Value};
use tokio::sync::oneshot;

use crate::command_args::{self, PaneLaunch, Program, RESIZE_STEP};
use crate::command_exec::check_cwd;
use crate::command_ids;
use crate::command_provider::PANE_CONTEXTS;
use crate::pane::{PaneId, SplitDirection};
use crate::pane_actions::SplitRequest;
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

fn split_descriptor(id: CommandId) -> CommandDescriptor {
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

fn target_pane(call: &Call) -> Result<&str, CommandError> {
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

pub(crate) struct AwaitedPaneSplit {
    reply: oneshot::Sender<CommandResult>,
    expected_stored_pane: Option<u64>,
    revision: Option<u64>,
    applied: Option<(u64, Option<PaneId>)>,
    local_tab: Option<u64>,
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

fn split_handler(workspace: &Entity<Workspace>, direction: SplitDirection) -> Handler {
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
        focused_pane, install, on_pane, open_ssh, open_terminal, pane_count, public_id, run,
        two_panes,
    };
    use crate::pane::PaneId;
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
