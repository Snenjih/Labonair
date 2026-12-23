// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The `tab::*` commands and the image-viewer zoom commands as registered
//! commands (ADR 0005). The dispatcher resolves the tab or pane and checks the
//! SSH host policy before a handler runs; the handlers only act on the ids
//! they are given.

use std::rc::Rc;
use std::time::Duration;

use gpui::{App, Context, Entity, Task, Window};
use labonair_commands::{Call, Commands, Handler};
use labonair_commands_core::{
    Access, Actor, ArgKind, ArgSpec, CommandContext, CommandDescriptor, CommandError, CommandIcon,
    CommandId, CommandRegistryError, CommandResult, ResultSchema, Scope,
};
use labonair_editor_ui::PreviewImageAction;
use labonair_workspace_storage::TabId;
use serde_json::{json, Value};
use tokio::sync::oneshot;

use crate::command_args::{self, PaneLaunch};
use crate::command_exec::{check_cwd, tab_public};
use crate::command_ids;
use crate::pane::WorkspaceLayout;
use crate::pane_commands::{created_ids, window_handler, Created};
use crate::pane_kind::PaneKind;
use crate::spaces::SpaceId;
use crate::tabs::TabData;
use crate::PaneEntry;
use crate::Workspace;

/// How long a command waits for the server to push the tab it added.
const TAB_PUSH_TIMEOUT: Duration = Duration::from_secs(10);

const SELECT_NUMBERED: [CommandId; 9] = [
    command_ids::TAB_SELECT_1,
    command_ids::TAB_SELECT_2,
    command_ids::TAB_SELECT_3,
    command_ids::TAB_SELECT_4,
    command_ids::TAB_SELECT_5,
    command_ids::TAB_SELECT_6,
    command_ids::TAB_SELECT_7,
    command_ids::TAB_SELECT_8,
    command_ids::TAB_SELECT_9,
];

const PREVIEW_IMAGE: [(CommandId, PreviewImageAction); 5] = [
    (
        command_ids::PREVIEW_IMAGE_ZOOM_IN,
        PreviewImageAction::ZoomIn,
    ),
    (
        command_ids::PREVIEW_IMAGE_ZOOM_OUT,
        PreviewImageAction::ZoomOut,
    ),
    (
        command_ids::PREVIEW_IMAGE_RESET_ZOOM,
        PreviewImageAction::ResetZoom,
    ),
    (
        command_ids::PREVIEW_IMAGE_ZOOM_TO_ACTUAL_SIZE,
        PreviewImageAction::ZoomToActualSize,
    ),
    (
        command_ids::PREVIEW_IMAGE_ZOOM_TO_FIT,
        PreviewImageAction::ZoomToFit,
    ),
];

/// Which tab `tab::Select` shows.
#[derive(Clone, Debug, PartialEq, Eq)]
enum TabSelector {
    /// 1-based, counting like `tab::Select1`..`tab::Select9`.
    Index(usize),
    /// `tab:<uuid>`.
    Id(String),
}

impl TabSelector {
    fn parse(args: &Value) -> Result<Self, CommandError> {
        let index = args.get("index").and_then(Value::as_u64);
        let id = args.get("id").and_then(Value::as_str);
        match (index, id) {
            (Some(index @ 1..), None) => Ok(Self::Index(index as usize)),
            (None, Some(id)) => Ok(Self::Id(id.to_owned())),
            _ => Err(CommandError::bad_args(
                "give exactly one of `index` (from 1) or `id`",
            )),
        }
    }
}

fn tab_ref() -> ResultSchema {
    ResultSchema::object([("tab", ResultSchema::string())])
}

fn new_terminal_descriptor() -> CommandDescriptor {
    command_args::with_launch_args(
        CommandDescriptor::new(command_ids::TAB_NEW_TERMINAL, "New Terminal Tab", "Layout")
            .with_default_binding("cmd-t", None)
            .with_icon(CommandIcon::Terminal),
    )
    .with_access(Access::Execute)
    .with_scope(Scope::Space)
    .with_result(created_ids())
}

fn new_editor_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(command_ids::TAB_NEW_EDITOR, "New Editor Tab", "Layout")
        .with_default_binding("cmd-e", None)
        .with_icon(CommandIcon::File)
        .with_access(Access::Change)
        .with_scope(Scope::Space)
        .with_result(created_ids())
}

fn select_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(command_ids::TAB_SELECT, "Select Tab", "Layout")
        .without_palette_row()
        .with_arg(ArgSpec::optional(
            "index",
            ArgKind::Integer,
            "Tab position, from 1",
        ))
        .with_arg(ArgSpec::optional("id", ArgKind::String, "`tab:<uuid>`"))
        .with_access(Access::Change)
        .with_scope(Scope::App)
}

fn select_numbered_descriptor(index: usize) -> CommandDescriptor {
    CommandDescriptor::new(
        SELECT_NUMBERED[index - 1],
        format!("Select Tab {index}"),
        "Tab Actions",
    )
    .with_default_binding(format!("cmd-{index}"), None)
    .with_icon(CommandIcon::Terminal)
    .with_access(Access::Change)
    .with_scope(Scope::App)
}

fn cycle_descriptor(id: CommandId) -> CommandDescriptor {
    let (title, bindings): (&str, [&str; 2]) = if id == command_ids::TAB_NEXT {
        ("Next Tab", ["ctrl-tab", "cmd-shift-]"])
    } else {
        ("Previous Tab", ["ctrl-shift-tab", "cmd-shift-["])
    };
    let mut descriptor = CommandDescriptor::new(id, title, "Tab Actions")
        .with_icon(CommandIcon::ChevronRight)
        .with_access(Access::Change)
        .with_scope(Scope::Window);
    for binding in bindings {
        descriptor = descriptor.with_default_binding(binding, None);
    }
    descriptor
}

fn rename_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(command_ids::TAB_RENAME, "Rename Tab", "Layout")
        .with_icon(CommandIcon::Edit)
        .with_arg(ArgSpec::optional(
            "label",
            ArgKind::String,
            "New title; empty restores the default, absent edits inline",
        ))
        .with_access(Access::Change)
        .with_scope(Scope::Tab)
        .with_result(tab_ref())
}

fn duplicate_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(command_ids::TAB_DUPLICATE, "Duplicate Tab", "Layout")
        .with_icon(CommandIcon::Copy)
        .with_access(Access::Execute)
        .with_scope(Scope::Tab)
}

fn reopen_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(command_ids::TAB_REOPEN, "Reopen Closed Tab", "Tab Actions")
        .with_icon(CommandIcon::Copy)
        .with_access(Access::Execute)
        .with_scope(Scope::App)
        .with_result(tab_ref())
}

fn move_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(command_ids::TAB_MOVE, "Move Tab", "Layout")
        .without_palette_row()
        .with_arg(ArgSpec::required("tab", ArgKind::String, "`tab:<uuid>`"))
        .with_arg(ArgSpec::optional(
            "space",
            ArgKind::String,
            "Destination `space:<uuid>`",
        ))
        .with_arg(ArgSpec::required(
            "index",
            ArgKind::Integer,
            "Zero-based position",
        ))
        .with_access(Access::Change)
        .with_scope(Scope::App)
        .with_result(tab_ref())
}

fn pin_descriptor(id: CommandId, title: &'static str) -> CommandDescriptor {
    CommandDescriptor::new(id, title, "Layout")
        .without_palette_row()
        .with_access(Access::Change)
        .with_scope(Scope::Tab)
        .with_result(tab_ref())
}

struct TabMoveArgs {
    tab: String,
    space: Option<String>,
    index: u32,
}

impl TabMoveArgs {
    fn parse(args: &Value) -> Result<Self, CommandError> {
        Ok(Self {
            tab: args
                .get("tab")
                .and_then(Value::as_str)
                .ok_or_else(|| CommandError::bad_args("missing argument `tab`"))?
                .to_owned(),
            space: args.get("space").and_then(Value::as_str).map(str::to_owned),
            index: args
                .get("index")
                .and_then(Value::as_u64)
                .and_then(|index| u32::try_from(index).ok())
                .ok_or_else(|| CommandError::bad_args("`index` must be a non-negative integer"))?,
        })
    }
}

fn focus_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(command_ids::TAB_FOCUS, "Focus Tab", "Layout")
        .without_palette_row()
        .target_required()
        .with_access(Access::Change)
        .with_scope(Scope::Tab)
        .with_result(tab_ref())
}

fn save_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(command_ids::TAB_SAVE, "Save", "Tab Actions")
        .with_icon(CommandIcon::Edit)
        .with_access(Access::Change)
        .with_scope(Scope::Editor)
}

fn preview_image_descriptor(id: CommandId) -> CommandDescriptor {
    let (title, bindings): (&str, &[&str]) = match id {
        command_ids::PREVIEW_IMAGE_ZOOM_IN => ("Image Viewer: Zoom In", &["cmd-=", "cmd-+"]),
        command_ids::PREVIEW_IMAGE_ZOOM_OUT => ("Image Viewer: Zoom Out", &["cmd--"]),
        command_ids::PREVIEW_IMAGE_RESET_ZOOM => ("Image Viewer: Reset Zoom", &["cmd-0"]),
        command_ids::PREVIEW_IMAGE_ZOOM_TO_ACTUAL_SIZE => ("Image Viewer: Actual Size", &["cmd-1"]),
        _ => ("Image Viewer: Fit to Window", &["cmd-shift-0"]),
    };
    let mut descriptor = CommandDescriptor::new(id, title, "Image Viewer")
        .with_contexts(&[CommandContext::Preview])
        .with_access(Access::Change)
        .with_scope(Scope::Editor);
    for binding in bindings {
        descriptor = descriptor.with_default_binding(*binding, Some(CommandContext::Preview));
    }
    descriptor
}

/// The descriptors of the commands [`register_commands`] registers.
pub(crate) fn command_descriptors() -> Vec<CommandDescriptor> {
    [
        new_terminal_descriptor(),
        new_editor_descriptor(),
        select_descriptor(),
        cycle_descriptor(command_ids::TAB_NEXT),
        cycle_descriptor(command_ids::TAB_PREV),
        rename_descriptor(),
        duplicate_descriptor(),
        reopen_descriptor(),
        move_descriptor(),
        pin_descriptor(command_ids::TAB_PIN, "Pin Tab"),
        pin_descriptor(command_ids::TAB_UNPIN, "Unpin Tab"),
        focus_descriptor(),
        save_descriptor(),
    ]
    .into_iter()
    .chain((1..=9).map(select_numbered_descriptor))
    .chain(
        PREVIEW_IMAGE
            .iter()
            .map(|(id, _)| preview_image_descriptor(*id)),
    )
    .collect()
}

/// Register the tab commands.
pub(crate) fn register_commands(
    commands: &mut Commands,
    workspace: &Entity<Workspace>,
) -> Result<(), CommandRegistryError> {
    commands.register(new_terminal_descriptor(), new_terminal_handler(workspace))?;
    commands.register(
        new_editor_descriptor(),
        window_handler(workspace, |workspace, _, window, cx| {
            let tab = workspace.new_editor_tab(window, cx);
            let pane = workspace.focused_pane(tab);
            Ok(workspace.created(tab, pane, cx))
        }),
    )?;
    commands.register(
        select_descriptor(),
        window_handler(workspace, |workspace, call, window, cx| {
            let selector = TabSelector::parse(&call.args)?;
            workspace.select_tab_command(&selector, window, cx)
        }),
    )?;
    for index in 1..=SELECT_NUMBERED.len() {
        commands.register(
            select_numbered_descriptor(index),
            window_handler(workspace, move |workspace, _, window, cx| {
                workspace.select_tab_command(&TabSelector::Index(index), window, cx)
            }),
        )?;
    }
    for (id, forward) in [
        (command_ids::TAB_NEXT, true),
        (command_ids::TAB_PREV, false),
    ] {
        commands.register(
            cycle_descriptor(id),
            window_handler(workspace, move |workspace, _, window, cx| {
                workspace.cycle(forward, window, cx);
                Ok(Value::Null)
            }),
        )?;
    }
    commands.register(
        rename_descriptor(),
        window_handler(workspace, |workspace, call, window, cx| {
            let tab = workspace.tab_with_public_id(target_tab(call)?, cx)?;
            match call.args.get("label").and_then(Value::as_str) {
                Some(label) => {
                    let label = label.trim();
                    let title = (!label.is_empty()).then(|| label.to_owned());
                    workspace.set_tab_title(tab, title, cx);
                }
                None if call.actor == Actor::Automation && call.explicit_target => {
                    return Err(CommandError::bad_args("`label` is required with a target"))
                }
                None => workspace.begin_tab_rename(tab, window, cx),
            }
            Ok(workspace.tab_result(tab, cx))
        }),
    )?;
    commands.register(
        duplicate_descriptor(),
        window_handler(workspace, |workspace, call, window, cx| {
            let tab = workspace.tab_with_public_id(target_tab(call)?, cx)?;
            workspace.duplicate_tab(tab, window, cx)?;
            Ok(Value::Null)
        }),
    )?;
    commands.register(
        reopen_descriptor(),
        window_handler(workspace, |workspace, _, window, cx| {
            workspace.reopen_last_tab(window, cx)
        }),
    )?;
    commands.register(move_descriptor(), move_tab_handler(workspace))?;
    for (id, pinned) in [
        (command_ids::TAB_PIN, true),
        (command_ids::TAB_UNPIN, false),
    ] {
        commands.register(
            pin_descriptor(id, if pinned { "Pin Tab" } else { "Unpin Tab" }),
            window_handler(workspace, move |workspace, call, _window, cx| {
                let tab = workspace.tab_with_public_id(target_tab(call)?, cx)?;
                workspace.set_tab_pinned(tab, pinned, cx);
                Ok(workspace.tab_result(tab, cx))
            }),
        )?;
    }
    commands.register(
        focus_descriptor(),
        window_handler(workspace, |workspace, call, window, cx| {
            let tab = workspace.tab_with_public_id(target_tab(call)?, cx)?;
            workspace.show_tab(tab, window, cx)?;
            Ok(workspace.tab_result(tab, cx))
        }),
    )?;
    commands.register(
        save_descriptor(),
        window_handler(workspace, |workspace, call, _, cx| {
            workspace.save_editor_pane(target_pane(call)?, cx)
        }),
    )?;
    for (id, action) in PREVIEW_IMAGE {
        commands.register(
            preview_image_descriptor(id),
            window_handler(workspace, move |workspace, call, window, cx| {
                workspace.apply_preview_image_action(target_pane(call)?, action, window, cx)
            }),
        )?;
    }
    Ok(())
}

fn target_tab(call: &Call) -> Result<&str, CommandError> {
    call.target
        .tab
        .as_deref()
        .ok_or_else(|| CommandError::unavailable("the command needs a tab"))
}

fn target_pane(call: &Call) -> Result<&str, CommandError> {
    call.target
        .pane
        .as_deref()
        .ok_or_else(|| CommandError::unavailable("the command needs a pane"))
}

/// A tab the server has not pushed yet, and who waits for it.
pub(crate) struct AwaitedTab {
    tab: TabId,
    reply: oneshot::Sender<CommandResult>,
    /// Fails the wait when the push does not arrive; dropped with the entry.
    _timeout: Task<()>,
}

pub(crate) struct AwaitedMove {
    pub(crate) destination: SpaceId,
    pub(crate) source_space: labonair_workspace_storage::SpaceId,
    pub(crate) shared_tab: TabId,
    pub(crate) public_tab: String,
    pub(crate) source_revision: Option<u64>,
    reply: oneshot::Sender<CommandResult>,
}

impl AwaitedMove {
    pub(crate) fn resolve(self, result: CommandResult) {
        let _ = self.reply.send(result);
    }
}

fn new_terminal_handler(workspace: &Entity<Workspace>) -> Handler {
    let workspace = workspace.downgrade();
    Rc::new(move |call, cx| {
        let started = (|| {
            let launch = command_args::launch(&call.args)?;
            let window = call
                .window
                .ok_or_else(|| CommandError::unavailable("no window available"))?;
            let through_server = call.actor == Actor::User
                && !call.explicit_target
                && launch == PaneLaunch::default();
            let focus_default = !call.explicit_target;
            window
                .update(cx, |_, window, cx| {
                    workspace.update(cx, |workspace, cx| {
                        workspace.new_terminal_command(
                            launch,
                            through_server,
                            focus_default,
                            window,
                            cx,
                        )
                    })
                })
                .map_err(|_| CommandError::unavailable("the window is gone"))?
                .map_err(|_| crate::pane_commands::workspace_gone())?
        })();
        match started {
            Ok(created) => created.into_task(cx),
            Err(error) => Task::ready(Err(error)),
        }
    })
}

fn move_tab_handler(workspace: &Entity<Workspace>) -> Handler {
    let workspace = workspace.downgrade();
    Rc::new(move |call, cx| {
        let args = match TabMoveArgs::parse(&call.args) {
            Ok(args) => args,
            Err(error) => return Task::ready(Err(error)),
        };
        match workspace.update(cx, |workspace, cx| workspace.move_tab_command(args, cx)) {
            Ok(task) => task,
            Err(_) => Task::ready(Err(crate::pane_commands::workspace_gone())),
        }
    })
}

impl Workspace {
    /// `Ok(tab)` for the tab with this public id.
    pub(crate) fn tab_with_public_id(&self, id: &str, cx: &App) -> Result<u64, CommandError> {
        self.tabs
            .read(cx)
            .tabs()
            .iter()
            .find(|tab| tab_public(tab.shared_id) == id)
            .map(|tab| tab.id)
            .ok_or_else(|| CommandError::unavailable("the tab is gone"))
    }

    fn tab_result(&self, tab: u64, cx: &App) -> Value {
        let id = self
            .tabs
            .read(cx)
            .get(tab)
            .map(|tab| tab_public(tab.shared_id));
        json!({ "tab": id })
    }

    fn move_tab_command(
        &mut self,
        args: TabMoveArgs,
        cx: &mut Context<Self>,
    ) -> Task<CommandResult> {
        let tab = match self.tab_with_public_id(&args.tab, cx) {
            Ok(tab) => tab,
            Err(error) => return Task::ready(Err(error)),
        };
        let Some(source_space) = self.tabs.read(cx).get(tab).map(|tab| tab.space_id) else {
            return Task::ready(Err(CommandError::no_target("no such tab")));
        };
        let target_space = args.space.as_deref().map_or(Some(source_space), |public| {
            self.spaces
                .read(cx)
                .spaces()
                .iter()
                .find(|space| crate::command_exec::space_public(space.shared_id) == public)
                .map(|space| space.id)
        });
        let Some(target_space) = target_space else {
            return Task::ready(Err(CommandError::no_target("no such Space")));
        };
        let Some(shared_tab) = self.tabs.read(cx).get(tab).map(|tab| tab.shared_id) else {
            return Task::ready(Err(CommandError::no_target("no such tab")));
        };
        if source_space == target_space {
            let tabs = self.tabs.read(cx).tabs_in_space(source_space);
            let Some(target) = tabs
                .get((args.index as usize).min(tabs.len().saturating_sub(1)))
                .map(|tab| tab.id)
            else {
                return Task::ready(Err(CommandError::no_target("the Space has no tabs")));
            };
            self.move_tab(tab, target, cx);
            return Task::ready(Ok(self.tab_result(tab, cx)));
        }
        if !self.shared_ready {
            let moved = self.tabs.update(cx, |tabs, cx| {
                tabs.move_to_space(tab, target_space, args.index as usize, cx)
            });
            if !moved {
                return Task::ready(Err(CommandError::no_target("no such tab or Space")));
            }
            self.save_session_soon(cx);
            return Task::ready(Ok(self.tab_result(tab, cx)));
        }
        if self.shared_transition_pending || self.pending_shared_join.is_some() {
            return Task::ready(Err(CommandError::unavailable(
                "a Space change is already in progress",
            )));
        }
        let Some(base) = self.shared_base.as_ref() else {
            return Task::ready(Err(CommandError::unavailable(
                "the source Space is not ready",
            )));
        };
        let source_shared = self
            .spaces
            .read(cx)
            .get(source_space)
            .map(|space| space.shared_id);
        let destination_shared = self
            .spaces
            .read(cx)
            .get(target_space)
            .map(|space| space.shared_id);
        let (Some(source_shared), Some(destination_shared)) = (source_shared, destination_shared)
        else {
            return Task::ready(Err(CommandError::no_target("no such Space")));
        };
        if source_shared != base.id {
            return Task::ready(Err(CommandError::unavailable(
                "only tabs in the held Space can be moved",
            )));
        }
        if self.tabs.read(cx).get(tab).is_some_and(|tab| tab.dirty) {
            return Task::ready(Err(CommandError::unavailable(
                "save the editor before moving its tab to another Space",
            )));
        }
        let public_tab = tab_public(shared_tab);
        if self.shared_sync.pending_move.is_some() {
            return Task::ready(Err(CommandError::unavailable(
                "another cross-Space tab move is still in progress",
            )));
        }
        let (reply, receiver) = oneshot::channel();
        self.shared_sync.pending_move = Some(AwaitedMove {
            destination: target_space,
            source_space: source_shared,
            shared_tab,
            public_tab,
            source_revision: None,
            reply,
        });
        self.submit_tab_intent(
            crate::tab_intents::TabIntent::MoveToSpace {
                tab: shared_tab,
                destination: destination_shared,
                position: args.index,
            },
            cx,
        );
        cx.spawn(async move |_, _| {
            receiver.await.unwrap_or_else(|_| {
                Err(CommandError::unavailable(
                    "the Workspace closed before the tab move completed",
                ))
            })
        })
    }

    fn reopen_last_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) -> CommandResult {
        let closed = self
            .closed_tabs
            .back()
            .cloned()
            .ok_or_else(|| CommandError::no_target("no recently closed tab"))?;
        let reopened = match closed.kind {
            PaneKind::Editor => {
                if let Some(path) = closed.data.path.clone() {
                    self.open_file(path, false, window, cx);
                    self.tabs.read(cx).active_id()
                } else {
                    self.new_editor_tab(window, cx)
                }
            }
            PaneKind::Terminal => {
                let launch = PaneLaunch {
                    cwd: closed.data.cwd.clone(),
                    ..PaneLaunch::default()
                };
                let _ = self.new_local_terminal(launch, true, window, cx)?;
                self.tabs.read(cx).active_id()
            }
            _ => {
                return Err(CommandError::unavailable(
                    "this tab type cannot be reopened",
                ))
            }
        };
        if let Some(title) = closed.custom_title {
            self.set_tab_title(reopened, Some(title), cx);
        }
        if closed.pinned {
            self.set_tab_pinned(reopened, true, cx);
        }
        self.closed_tabs.pop_back();
        Ok(self.tab_result(reopened, cx))
    }

    /// Show `tab`, switching to its Space first.
    fn show_tab(
        &mut self,
        tab: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), CommandError> {
        let space = self
            .tabs
            .read(cx)
            .get(tab)
            .map(|tab| tab.space_id)
            .ok_or_else(|| CommandError::unavailable("the tab is gone"))?;
        if space != self.spaces.read(cx).active_id() {
            self.switch_space(space, cx);
            if space != self.spaces.read(cx).active_id() {
                return Err(CommandError::unavailable(
                    "the tab's Space is still being opened",
                ));
            }
        }
        self.select_tab(tab, window, cx);
        Ok(())
    }

    fn select_tab_command(
        &mut self,
        selector: &TabSelector,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> CommandResult {
        let tabs = self.tabs.read(cx);
        let found = match selector {
            TabSelector::Index(index) => tabs.tabs().get(index - 1),
            TabSelector::Id(id) => tabs
                .tabs()
                .iter()
                .find(|tab| tab_public(tab.shared_id) == *id),
        };
        let tab = found
            .map(|tab| tab.id)
            .ok_or_else(|| CommandError::no_target("no such tab"))?;
        self.show_tab(tab, window, cx)?;
        Ok(Value::Null)
    }

    fn new_terminal_command(
        &mut self,
        launch: PaneLaunch,
        through_server: bool,
        focus_default: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Created, CommandError> {
        if !through_server {
            return self
                .new_local_terminal(launch, focus_default, window, cx)
                .map(Created::Ready);
        }
        if !self.can_publish_now(cx) {
            return Err(CommandError::unavailable(
                "the Workspace is not connected to the session server yet",
            ));
        }
        let cwd = self.terminal_spawn_cwd(cx);
        let tab = self
            .start_terminal_tab(cwd, cx)
            .ok_or_else(|| CommandError::failed("the terminal could not be started"))?;
        Ok(Created::Pending(self.await_created_tab(tab, cx)))
    }

    /// A terminal tab that exists in this window only; the server does not
    /// hold it.
    fn new_local_terminal(
        &mut self,
        launch: PaneLaunch,
        focus_default: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> CommandResult {
        check_cwd(&launch)?;
        let focus = launch.focus.unwrap_or(focus_default);
        let cwd = launch.cwd.clone().or_else(|| self.terminal_spawn_cwd(cx));
        let argv = match &launch.program {
            Some(command_args::Program::Argv(argv)) => Some(argv.as_slice()),
            _ => None,
        };
        let Some((session_id, handle, scrollback_id)) =
            self.spawn_session_with(cwd.clone(), None, None, argv, cx)
        else {
            return Err(CommandError::failed("the terminal could not be started"));
        };
        if let Some(command_args::Program::Input(input)) = &launch.program {
            let _ = handle.write(input.as_bytes());
        }
        let pane = crate::pane::next_id();
        let tab = self.tabs.update(cx, |tabs, cx| {
            let data = TabData {
                session_id: Some(session_id),
                cwd,
                ..TabData::default()
            };
            if focus {
                tabs.open(PaneKind::Terminal, data, cx)
            } else {
                tabs.open_in_background(PaneKind::Terminal, data, cx)
            }
        });
        let view = self.new_terminal_view(handle, tab, pane, window, cx);
        self.panes.set_terminal(
            pane,
            PaneEntry {
                session_id,
                view,
                scrollback_id,
            },
        );
        self.register_pane(pane, PaneKind::Terminal);
        self.layouts.insert(tab, WorkspaceLayout::new(pane));
        self.set_pane_label(pane, launch.label, cx);
        if focus {
            self.focus_active(window, cx);
        }
        Ok(self.created(tab, pane, cx))
    }

    pub(crate) fn await_created_tab(
        &mut self,
        tab: TabId,
        cx: &mut Context<Self>,
    ) -> oneshot::Receiver<CommandResult> {
        let (reply, receiver) = oneshot::channel();
        let timeout = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TAB_PUSH_TIMEOUT).await;
            this.update(cx, |this, _| {
                this.fail_created_tab(
                    tab,
                    CommandError::failed("the tab did not appear within the time limit"),
                )
            })
            .ok();
        });
        self.shared_sync.created_tabs.push(AwaitedTab {
            tab,
            reply,
            _timeout: timeout,
        });
        receiver
    }

    /// Answer the commands whose tab the last push opened.
    pub(crate) fn resolve_created_tabs(&mut self, cx: &mut Context<Self>) {
        for awaited in std::mem::take(&mut self.shared_sync.created_tabs) {
            let local = self
                .tabs
                .read(cx)
                .tabs()
                .iter()
                .find(|tab| tab.shared_id == awaited.tab)
                .map(|tab| tab.id)
                .filter(|tab| self.layouts.contains_key(tab));
            match local {
                Some(tab) => {
                    let pane = self.focused_pane(tab);
                    let ids = self.created(tab, pane, cx);
                    let _ = awaited.reply.send(Ok(ids));
                }
                None => self.shared_sync.created_tabs.push(awaited),
            }
        }
    }

    /// End the wait for `tab` with `error`.
    pub(crate) fn fail_created_tab(&mut self, tab: TabId, error: CommandError) {
        let waiting = &mut self.shared_sync.created_tabs;
        if let Some(index) = waiting.iter().position(|awaited| awaited.tab == tab) {
            let _ = waiting.remove(index).reply.send(Err(error));
        }
    }

    /// Open a fresh copy of `tab`: terminal tabs start a new local shell in
    /// the tab's directory, editor tabs reopen the file.
    pub(crate) fn duplicate_tab(
        &mut self,
        tab: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), CommandError> {
        let Some(source) = self.tabs.read(cx).get(tab).cloned() else {
            return Err(CommandError::unavailable("the tab is gone"));
        };
        match source.kind {
            PaneKind::Terminal => {
                if !self.can_publish_now(cx) {
                    return Err(CommandError::unavailable(
                        "the Workspace is not connected to the session server yet",
                    ));
                }
                let cwd = self.local_cwd_of_tab(tab, cx);
                self.start_terminal_tab(cwd, cx)
                    .ok_or_else(|| CommandError::failed("the terminal could not be started"))?;
            }
            PaneKind::Editor => {
                if let Some(path) = source.data.path {
                    self.open_file(path, false, window, cx);
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// The directory of the focused local terminal of `tab`; the workspace's
    /// own directory when that pane has none or is a remote shell.
    fn local_cwd_of_tab(&self, tab: u64, cx: &App) -> Option<String> {
        let pane = self.focused_pane(tab);
        self.panes
            .terminal(pane)
            .filter(|_| self.pane_ssh_host(pane).is_none())
            .and_then(|entry| entry.view.read(cx).cwd())
            .or_else(|| self.terminal_spawn_cwd(cx))
    }

    fn save_editor_pane(&mut self, pane_id: &str, cx: &mut Context<Self>) -> CommandResult {
        let (_, pane) = self.pane_with_public_id(pane_id, cx)?;
        let (editor, _) = self
            .editor_binding(pane, cx)
            .ok_or_else(|| CommandError::unavailable("the pane is not an editor"))?;
        editor.update(cx, |editor, cx| editor.save(cx));
        Ok(Value::Null)
    }

    fn apply_preview_image_action(
        &mut self,
        pane_id: &str,
        action: PreviewImageAction,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> CommandResult {
        let (_, pane) = self.pane_with_public_id(pane_id, cx)?;
        let (editor, _) = self
            .editor_binding(pane, cx)
            .ok_or_else(|| CommandError::unavailable("the pane is not an editor"))?;
        let viewport = window.viewport_size();
        editor.update(cx, |editor, cx| {
            editor.perform_preview_image_action(
                action,
                f32::from(viewport.width),
                f32::from(viewport.height),
                cx,
            )
        });
        Ok(Value::Null)
    }
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;
    use labonair_commands_core::{Actor, CommandErrorCode, CommandTarget};
    use serde_json::json;

    use super::*;
    use crate::command_test_support::{
        active_tab, add_terminal, install, install_with_picker, on_pane, on_tab, open_ssh,
        open_terminal, run, set_known_hosts, tabs,
    };
    use crate::test_fixture::Fixture;

    #[test]
    fn selectors_need_exactly_one_of_index_and_id() {
        assert_eq!(
            TabSelector::parse(&json!({"index": 2})),
            Ok(TabSelector::Index(2))
        );
        assert_eq!(
            TabSelector::parse(&json!({"id": "tab:x"})),
            Ok(TabSelector::Id("tab:x".into()))
        );
        for bad in [
            json!({}),
            json!({"index": 0}),
            json!({"index": 1, "id": "tab:x"}),
        ] {
            let error = TabSelector::parse(&bad).unwrap_err();
            assert_eq!(error.code, CommandErrorCode::BadArgs, "{bad}");
        }
    }

    #[test]
    fn only_the_select_command_with_arguments_is_hidden_from_the_palette() {
        for descriptor in command_descriptors() {
            let hidden = [
                command_ids::TAB_SELECT,
                command_ids::TAB_FOCUS,
                command_ids::TAB_MOVE,
                command_ids::TAB_PIN,
                command_ids::TAB_UNPIN,
            ];
            assert_eq!(
                descriptor.appears_in_palette(),
                !hidden.contains(&descriptor.id),
                "{}",
                descriptor.id
            );
        }
    }

    #[gpui::test]
    fn switch_tab_row_activates_the_tab(cx: &mut TestAppContext) {
        use labonair_command_palette_core::{PaletteWorkspace, SubmenuAction};

        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        open_terminal(&fixture, cx);
        add_terminal(&fixture, cx, 2);
        let tabs_before = tabs(&fixture, cx);
        let current_tab = active_tab(&fixture, cx);
        let (target_tab, target_id) = tabs_before
            .iter()
            .find(|(id, _)| *id != current_tab)
            .cloned()
            .expect("a second tab exists");
        assert_ne!(current_tab, target_tab);

        let action = fixture.workspace.read_with(cx, |workspace, cx| {
            let rows = PaletteWorkspace::palette_tab_rows(workspace, cx);
            crate::command_provider::tabs_submenu(
                rows.into_iter()
                    .map(|row| (row.id, row.label, row.kind_title)),
            )
            .items
            .into_iter()
            .find(|row| row.id == target_id)
            .expect("switch-tab row")
            .action
        });
        let SubmenuAction::Run { id, args, target } = action else {
            panic!("switch-tab row must dispatch a command");
        };

        run(cx, id, args, Actor::User, target).expect("tab select succeeds");

        let (_, active_public_id) = tabs(&fixture, cx)
            .into_iter()
            .find(|(id, _)| *id == active_tab(&fixture, cx))
            .expect("active tab is listed");
        assert_eq!(active_public_id, target_id);
    }

    #[gpui::test]
    fn tab_move_to_another_space_is_a_command(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        open_terminal(&fixture, cx);
        let (source_id, source_public) = fixture.workspace.read_with(cx, |workspace, cx| {
            let source = workspace
                .spaces
                .read(cx)
                .active()
                .expect("held source Space");
            (
                source.id,
                crate::command_exec::space_public(source.shared_id),
            )
        });
        let (_, tab_public) = tabs(&fixture, cx).into_iter().next().expect("terminal tab");
        let destination = run(
            cx,
            command_ids::SPACE_NEW,
            Value::Null,
            Actor::User,
            CommandTarget::default(),
        )
        .unwrap()
        .get("space")
        .and_then(Value::as_str)
        .expect("new Space id")
        .to_owned();
        run(
            cx,
            command_ids::SPACE_SWITCH,
            json!({"space": source_public}),
            Actor::User,
            CommandTarget::default(),
        )
        .unwrap();
        fixture.wait(cx, "the source Space tab", |workspace, cx| {
            workspace.spaces.read(cx).active_id() == source_id
                && workspace
                    .tabs
                    .read(cx)
                    .tabs()
                    .iter()
                    .any(|tab| crate::command_exec::tab_public(tab.shared_id) == tab_public)
        });
        run(
            cx,
            command_ids::TAB_RENAME,
            json!({"label": "queued before move"}),
            Actor::User,
            on_tab(&tab_public),
        )
        .unwrap();
        let moved = run(
            cx,
            command_ids::TAB_MOVE,
            json!({"tab": tab_public.clone(), "space": destination.clone(), "index": 0}),
            Actor::User,
            CommandTarget::default(),
        )
        .unwrap();
        assert_eq!(moved, json!({"tab": tab_public.clone()}));
        fixture.wait(cx, "the cross-Space tab move", |workspace, cx| {
            let spaces = workspace.spaces.read(cx);
            let destination_id = spaces
                .spaces()
                .iter()
                .find(|space| crate::command_exec::space_public(space.shared_id) == destination)
                .map(|space| space.id);
            destination_id == Some(spaces.active_id())
                && workspace.tabs.read(cx).tabs().iter().any(|tab| {
                    tab.space_id != source_id
                        && crate::command_exec::tab_public(tab.shared_id) == tab_public
                        && tab.custom_title.as_deref() == Some("queued before move")
                })
        });
    }

    #[gpui::test]
    fn tab_reopen_restores_the_last_closed_tab(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        let closed = fixture.workspace.update_in(cx, |workspace, window, cx| {
            workspace.new_editor_tab(window, cx)
        });
        let public = fixture.workspace.read_with(cx, |workspace, cx| {
            tab_public(workspace.tabs.read(cx).get(closed).unwrap().shared_id)
        });
        run(
            cx,
            command_ids::TAB_CLOSE,
            json!({}),
            Actor::User,
            on_tab(&public),
        )
        .unwrap();
        fixture.wait(cx, "the closed editor tab", |workspace, cx| {
            workspace.tabs.read(cx).get(closed).is_none()
        });

        let result = run(
            cx,
            command_ids::TAB_REOPEN,
            json!({}),
            Actor::User,
            CommandTarget::default(),
        )
        .unwrap();
        let restored = fixture.workspace.read_with(cx, |workspace, cx| {
            let tabs = workspace.tabs.read(cx);
            assert_eq!(tabs.len(), 1);
            let tab = tabs.active().expect("reopened tab");
            assert_eq!(tab.kind, PaneKind::Editor);
            tab_public(tab.shared_id)
        });
        assert_eq!(result, json!({"tab": restored}));
    }

    #[gpui::test]
    fn tab_new_ssh_with_a_blocked_host_is_denied_for_automation(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &["blocked"], &["blocked"]);
        let error = run(
            cx,
            labonair_hosts::command_ids::NEW_SSH_TAB,
            json!({"host": "blocked"}),
            Actor::Automation,
            CommandTarget::default(),
        )
        .unwrap_err();
        assert_eq!(error.code, CommandErrorCode::Denied);
        assert!(fixture.workspace.read_with(cx, |workspace, _| workspace
            .panes
            .ssh_links()
            .next()
            .is_none()));
    }

    #[gpui::test]
    fn tab_new_ssh_with_an_unknown_host_is_denied_for_automation(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &["free"], &[]);
        let error = run(
            cx,
            labonair_hosts::command_ids::NEW_SSH_TAB,
            json!({"host": "unknown"}),
            Actor::Automation,
            CommandTarget::default(),
        )
        .unwrap_err();
        assert_eq!(error.code, CommandErrorCode::Denied);
    }

    #[gpui::test]
    fn tab_new_ssh_with_an_unknown_host_is_no_target_for_a_user(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        let error = run(
            cx,
            labonair_hosts::command_ids::NEW_SSH_TAB,
            json!({"host": "unknown"}),
            Actor::User,
            CommandTarget::default(),
        )
        .unwrap_err();
        assert_eq!(error.code, CommandErrorCode::NoTarget);
    }

    #[gpui::test]
    fn tab_new_ssh_without_a_host_opens_the_picker_for_a_user(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        let picker_calls = Rc::new(std::cell::RefCell::new(Vec::new()));
        let calls = picker_calls.clone();
        install_with_picker(
            &fixture,
            cx,
            &[],
            &[],
            Rc::new(move |sftp, _, _| {
                calls.borrow_mut().push(sftp);
            }),
        );
        let result = run(
            cx,
            labonair_hosts::command_ids::NEW_SSH_TAB,
            Value::Null,
            Actor::User,
            CommandTarget::default(),
        )
        .unwrap();
        assert_eq!(result, Value::Null);
        assert_eq!(*picker_calls.borrow(), [false]);
    }

    #[gpui::test]
    fn ssh_connect_click_dispatches_tab_new_ssh(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &["free"], &[]);
        set_known_hosts(&fixture, cx, &["free"]);
        let hosts = fixture
            .workspace
            .read_with(cx, |workspace, _| workspace.hosts_view());
        hosts.update(cx, |_, cx| {
            labonair_hosts_ui::dispatch_host_open_command("free".into(), false, cx)
        });
        fixture.wait(cx, "the SSH tab command", |workspace, _| {
            workspace.panes.ssh_links().count() == 1
        });
    }

    fn queued_input(fixture: &Fixture, cx: &mut gpui::VisualTestContext) -> Vec<String> {
        fixture.workspace.update(cx, |ws, cx| {
            let ssh_id = ws.panes.ssh_links().next().unwrap().ssh_id.clone();
            ws.ssh_connect
                .update(cx, |connect, _| connect.take_queued_input(&ssh_id))
        })
    }

    fn cd_line(dir: &str) -> String {
        format!(
            "cd {}\n",
            labonair_explorer_host::shell_quote(std::path::Path::new(dir))
        )
    }

    #[gpui::test]
    fn tab_new_ssh_with_a_cwd_changes_into_it_once_connected(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &["free"], &[]);
        set_known_hosts(&fixture, cx, &["free"]);
        run(
            cx,
            labonair_hosts::command_ids::NEW_SSH_TAB,
            json!({"host": "free", "cwd": "/srv/it's here"}),
            Actor::Automation,
            CommandTarget::default(),
        )
        .unwrap();
        assert_eq!(queued_input(&fixture, cx), [cd_line("/srv/it's here")]);
    }

    #[gpui::test]
    fn tab_new_ssh_with_a_relative_cwd_is_bad_args(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &["free"], &[]);
        set_known_hosts(&fixture, cx, &["free"]);
        let error = run(
            cx,
            labonair_hosts::command_ids::NEW_SSH_TAB,
            json!({"host": "free", "cwd": "srv"}),
            Actor::Automation,
            CommandTarget::default(),
        )
        .unwrap_err();
        assert_eq!(error.code, CommandErrorCode::BadArgs);
        assert!(tabs(&fixture, cx).is_empty());
    }

    #[gpui::test]
    fn open_ssh_terminal_in_without_a_connected_terminal_opens_a_tab(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &["free"], &[]);
        set_known_hosts(&fixture, cx, &["free"]);
        fixture.workspace.update_in(cx, |ws, window, cx| {
            assert!(ws.connected_ssh_terminal("free", cx).is_none());
            ws.open_ssh_terminal_in("free", "/srv", window, cx).unwrap();
        });
        assert_eq!(queued_input(&fixture, cx), [cd_line("/srv")]);
    }

    #[gpui::test]
    fn open_ssh_terminal_in_reuses_a_connected_terminal(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &["free"], &[]);
        set_known_hosts(&fixture, cx, &["free"]);
        open_ssh(&fixture, cx, "free");
        fixture.workspace.update_in(cx, |ws, window, cx| {
            let ssh_id = ws.panes.ssh_links().next().unwrap().ssh_id.clone();
            ws.ssh_connect.read(cx).store().update(cx, |store, cx| {
                store.set_state(
                    &ssh_id,
                    crate::ssh_connection::ConnectionState::Connected,
                    cx,
                )
            });
            assert!(ws.connected_ssh_terminal("free", cx).is_some());
            ws.open_ssh_terminal_in("free", "/srv", window, cx).unwrap();
        });
        assert_eq!(
            fixture
                .workspace
                .read_with(cx, |ws, _| ws.panes.ssh_links().count()),
            1
        );
    }

    #[gpui::test]
    fn tab_new_ssh_without_a_host_is_bad_args_for_automation(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        let error = run(
            cx,
            labonair_hosts::command_ids::NEW_SSH_TAB,
            Value::Null,
            Actor::Automation,
            CommandTarget::default(),
        )
        .unwrap_err();
        assert_eq!(error.code, CommandErrorCode::BadArgs);
    }

    #[gpui::test]
    fn tab_new_sftp_with_a_blocked_host_is_denied_for_automation(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &["blocked"], &["blocked"]);
        let error = run(
            cx,
            labonair_hosts::command_ids::NEW_SFTP_TAB,
            json!({"host": "blocked"}),
            Actor::Automation,
            CommandTarget::default(),
        )
        .unwrap_err();
        assert_eq!(error.code, CommandErrorCode::Denied);
    }

    #[gpui::test]
    fn tab_new_ssh_with_a_free_host_returns_the_new_ids(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &["free"], &[]);
        set_known_hosts(&fixture, cx, &["free"]);
        let result = run(
            cx,
            labonair_hosts::command_ids::NEW_SSH_TAB,
            json!({"host": "free"}),
            Actor::Automation,
            CommandTarget::default(),
        )
        .unwrap();
        let opened = tabs(&fixture, cx);
        assert_eq!(opened.len(), 1);
        assert_eq!(result["tab"], json!(opened[0].1));
        assert!(result["space"]
            .as_str()
            .is_some_and(|id| id.starts_with("space:")));
        assert!(result["pane"]
            .as_str()
            .is_some_and(|id| id.starts_with("pane:")));
    }

    #[gpui::test]
    fn tab_new_sftp_with_a_free_host_returns_the_new_ids(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &["free"], &[]);
        set_known_hosts(&fixture, cx, &["free"]);
        let result = run(
            cx,
            labonair_hosts::command_ids::NEW_SFTP_TAB,
            json!({"host": "free"}),
            Actor::Automation,
            CommandTarget::default(),
        )
        .unwrap();
        let opened = tabs(&fixture, cx);
        assert_eq!(opened.len(), 1);
        assert_eq!(result["tab"], json!(opened[0].1));
        assert!(result["space"]
            .as_str()
            .is_some_and(|id| id.starts_with("space:")));
        assert!(result["pane"]
            .as_str()
            .is_some_and(|id| id.starts_with("pane:")));
    }

    #[gpui::test]
    fn tab_new_terminal_returns_the_new_ids(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        let result = run(
            cx,
            command_ids::TAB_NEW_TERMINAL,
            Value::Null,
            Actor::User,
            CommandTarget::default(),
        )
        .unwrap();
        let opened = tabs(&fixture, cx);
        assert_eq!(opened.len(), 1);
        let (space, pane) = fixture.workspace.update(cx, |ws, cx| {
            let (tab, pane) = ws.active_pane(cx).unwrap();
            let space = ws.tabs.read(cx).get(tab).unwrap().space_id;
            (ws.space_id_of(space, cx), ws.public_pane_id(pane))
        });
        assert_eq!(
            result,
            json!({"space": space, "tab": opened[0].1, "pane": pane})
        );
    }

    #[gpui::test]
    fn tab_new_terminal_with_arguments_returns_the_new_ids(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        let result = run(
            cx,
            command_ids::TAB_NEW_TERMINAL,
            json!({"label": "build"}),
            Actor::Automation,
            CommandTarget::default(),
        )
        .unwrap();
        let opened = tabs(&fixture, cx);
        assert_eq!(opened.len(), 1);
        assert_eq!(result["tab"], json!(opened[0].1));
        let labelled = fixture.workspace.read_with(cx, |ws, cx| {
            ws.pane_candidates(cx)
                .into_iter()
                .find(|candidate| candidate.label.as_deref() == Some("build"))
                .and_then(|candidate| candidate.id)
        });
        assert_eq!(labelled.as_deref(), result["pane"].as_str());
    }

    #[gpui::test]
    fn tab_new_terminal_with_a_pane_target_keeps_focus(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        open_terminal(&fixture, cx);
        let first = active_tab(&fixture, cx);
        let pane = fixture.workspace.update(cx, |ws, cx| {
            ws.public_pane_id(ws.active_pane(cx).unwrap().1)
        });
        let result = run(
            cx,
            command_ids::TAB_NEW_TERMINAL,
            Value::Null,
            Actor::Automation,
            on_pane(&pane),
        )
        .unwrap();
        assert_eq!(tabs(&fixture, cx).len(), 2);
        assert_eq!(active_tab(&fixture, cx), first);
        assert!(result["pane"].as_str().unwrap().starts_with("pane:"));
    }

    #[gpui::test]
    fn a_tab_that_never_appears_fails_the_waiting_command(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        let tab = TabId::new();
        let mut receiver = fixture
            .workspace
            .update(cx, |ws, cx| ws.await_created_tab(tab, cx));
        assert!(receiver.try_recv().is_err());
        fixture.workspace.update(cx, |ws, _| {
            ws.fail_created_tab(tab, CommandError::failed("gone"))
        });
        let error = receiver.try_recv().unwrap().unwrap_err();
        assert_eq!(error.code, CommandErrorCode::Failed);
        assert!(fixture
            .workspace
            .read_with(cx, |ws, _| ws.shared_sync.created_tabs.is_empty()));
    }

    #[gpui::test]
    fn tab_new_editor_returns_the_new_ids(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        let result = run(
            cx,
            command_ids::TAB_NEW_EDITOR,
            Value::Null,
            Actor::User,
            CommandTarget::default(),
        )
        .unwrap();
        let opened = tabs(&fixture, cx);
        assert_eq!(opened.len(), 1);
        assert_eq!(result["tab"], json!(opened[0].1));
        let (tab, pane) = fixture
            .workspace
            .read_with(cx, |ws, cx| {
                ws.pane_with_public_id(result["pane"].as_str().unwrap(), cx)
            })
            .unwrap();
        assert_eq!((tab, pane), (opened[0].0, opened[0].0));
    }

    #[gpui::test]
    fn tab_select_by_index_and_by_id(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        open_terminal(&fixture, cx);
        add_terminal(&fixture, cx, 2);
        let opened = tabs(&fixture, cx);
        assert_eq!(opened.len(), 2);
        assert_eq!(active_tab(&fixture, cx), opened[1].0);

        let select = |cx: &mut _, id: CommandId, args: Value| {
            run(cx, id, args, Actor::User, CommandTarget::default())
        };
        select(cx, command_ids::TAB_SELECT, json!({"index": 1})).unwrap();
        assert_eq!(active_tab(&fixture, cx), opened[0].0);
        select(cx, command_ids::TAB_SELECT, json!({"id": opened[1].1})).unwrap();
        assert_eq!(active_tab(&fixture, cx), opened[1].0);
        select(cx, command_ids::TAB_SELECT_1, Value::Null).unwrap();
        assert_eq!(active_tab(&fixture, cx), opened[0].0);
        assert_eq!(
            select(cx, command_ids::TAB_SELECT, json!({"index": 9}))
                .unwrap_err()
                .code,
            CommandErrorCode::NoTarget
        );
        assert_eq!(
            select(cx, command_ids::TAB_SELECT, json!({}))
                .unwrap_err()
                .code,
            CommandErrorCode::BadArgs
        );
    }

    #[gpui::test]
    fn tab_next_and_prev_cycle_the_tabs(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        open_terminal(&fixture, cx);
        add_terminal(&fixture, cx, 2);
        let opened = tabs(&fixture, cx);
        let cycle = |cx: &mut _, id: CommandId| {
            run(cx, id, Value::Null, Actor::User, CommandTarget::default()).unwrap()
        };
        cycle(cx, command_ids::TAB_PREV);
        assert_eq!(active_tab(&fixture, cx), opened[0].0);
        cycle(cx, command_ids::TAB_NEXT);
        assert_eq!(active_tab(&fixture, cx), opened[1].0);
    }

    #[gpui::test]
    fn tab_focus_shows_the_named_tab(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        open_terminal(&fixture, cx);
        add_terminal(&fixture, cx, 2);
        let opened = tabs(&fixture, cx);
        assert_eq!(
            run(
                cx,
                command_ids::TAB_FOCUS,
                Value::Null,
                Actor::Automation,
                CommandTarget::default()
            )
            .unwrap_err()
            .code,
            CommandErrorCode::NoTarget
        );
        let result = run(
            cx,
            command_ids::TAB_FOCUS,
            Value::Null,
            Actor::Automation,
            on_tab(&opened[0].1),
        )
        .unwrap();
        assert_eq!(result, json!({"tab": opened[0].1}));
        assert_eq!(active_tab(&fixture, cx), opened[0].0);
    }

    #[gpui::test]
    fn tab_rename_with_an_explicit_target_keeps_focus(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        open_terminal(&fixture, cx);
        add_terminal(&fixture, cx, 2);
        let opened = tabs(&fixture, cx);
        let result = run(
            cx,
            command_ids::TAB_RENAME,
            json!({"label": " build "}),
            Actor::Automation,
            on_tab(&opened[0].1),
        )
        .unwrap();
        assert_eq!(result, json!({"tab": opened[0].1}));
        fixture.wait(cx, "the new title", |ws, cx| {
            ws.tabs
                .read(cx)
                .get(opened[0].0)
                .is_some_and(|tab| tab.label() == "build")
        });
        assert_eq!(active_tab(&fixture, cx), opened[1].0);
        let error = run(
            cx,
            command_ids::TAB_RENAME,
            Value::Null,
            Actor::Automation,
            on_tab(&opened[0].1),
        )
        .unwrap_err();
        assert_eq!(error.code, CommandErrorCode::BadArgs);
    }

    fn open_remote_editor(fixture: &Fixture, cx: &mut gpui::VisualTestContext) {
        let temp = fixture.root.join("remote.txt");
        std::fs::write(&temp, "server\n").unwrap();
        fixture.workspace.update_in(cx, |ws, window, cx| {
            ws.open_remote_edit(
                "session".into(),
                "/srv/remote.txt".into(),
                "remote-host".into(),
                temp.to_string_lossy().into_owned(),
                window,
                cx,
            )
        });
        fixture.wait(cx, "the file to load", |ws, cx| {
            ws.editors.values().any(|e| e.read(cx).path().is_some())
        });
    }

    #[gpui::test]
    fn tab_save_on_a_remote_editor_of_a_blocked_host_is_denied(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &["remote-host"], &["remote-host"]);
        open_remote_editor(&fixture, cx);
        let error = run(
            cx,
            command_ids::TAB_SAVE,
            Value::Null,
            Actor::Automation,
            CommandTarget::default(),
        )
        .unwrap_err();
        assert_eq!(error.code, CommandErrorCode::Denied);
    }

    #[gpui::test]
    fn tab_save_on_a_terminal_is_no_target(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        open_terminal(&fixture, cx);
        let error = run(
            cx,
            command_ids::TAB_SAVE,
            Value::Null,
            Actor::User,
            CommandTarget::default(),
        )
        .unwrap_err();
        assert_eq!(error.code, CommandErrorCode::NoTarget);
    }

    #[gpui::test]
    fn tab_save_on_a_local_editor_succeeds(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        let file = fixture.root.join("note.txt");
        std::fs::write(&file, "text\n").unwrap();
        fixture.workspace.update_in(cx, |ws, window, cx| {
            ws.open_file(file.to_string_lossy().into_owned(), false, window, cx)
        });
        let result = run(
            cx,
            command_ids::TAB_SAVE,
            Value::Null,
            Actor::Automation,
            CommandTarget::default(),
        )
        .unwrap();
        assert_eq!(result, Value::Null);
    }

    #[gpui::test]
    fn preview_image_zoom_on_a_blocked_remote_editor_is_denied(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &["remote-host"], &["remote-host"]);
        open_remote_editor(&fixture, cx);
        let error = run(
            cx,
            command_ids::PREVIEW_IMAGE_ZOOM_IN,
            Value::Null,
            Actor::Automation,
            CommandTarget::default(),
        )
        .unwrap_err();
        assert_eq!(error.code, CommandErrorCode::Denied);
    }

    #[gpui::test]
    fn tab_duplicate_of_an_ssh_tab_opens_a_local_shell(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &["free"], &[]);
        open_ssh(&fixture, cx, "free");
        let before = tabs(&fixture, cx);
        assert_eq!(before.len(), 1);
        let result = run(
            cx,
            command_ids::TAB_DUPLICATE,
            Value::Null,
            Actor::User,
            CommandTarget::default(),
        )
        .unwrap();
        assert_eq!(result, Value::Null);
        fixture.wait(cx, "the copy", |ws, cx| ws.tabs.read(cx).tabs().len() == 2);
        let copy = tabs(&fixture, cx)
            .into_iter()
            .find(|(key, _)| *key != before[0].0)
            .unwrap()
            .0;
        fixture.workspace.read_with(cx, |ws, _| {
            let pane = ws.focused_pane(copy);
            assert!(ws.panes.terminal(pane).is_some());
            assert!(ws.pane_ssh_host(pane).is_none());
            assert_eq!(ws.panes.ssh_links().count(), 1);
        });
    }

    #[gpui::test]
    fn tab_duplicate_of_a_blocked_ssh_tab_is_denied(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &["blocked"], &["blocked"]);
        open_ssh(&fixture, cx, "blocked");
        let error = run(
            cx,
            command_ids::TAB_DUPLICATE,
            Value::Null,
            Actor::Automation,
            CommandTarget::default(),
        )
        .unwrap_err();
        assert_eq!(error.code, CommandErrorCode::Denied);
        assert_eq!(tabs(&fixture, cx).len(), 1);
    }
}
