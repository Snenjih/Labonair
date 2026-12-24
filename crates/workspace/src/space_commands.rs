// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The `space::*` commands, the session and project-scope commands and the
//! source-control panel command as registered commands (ADR 0005).

use std::rc::Rc;
use std::time::Duration;

use gpui::{App, Context, Entity, Task};
use labonair_commands::{Call, Commands};
use labonair_commands_core::{
    Access, ArgKind, ArgSpec, CommandDescriptor, CommandError, CommandIcon, CommandRegistryError,
    CommandResult, ResultSchema, Scope,
};
use serde_json::{json, Value};
use tokio::sync::oneshot;

use crate::command_exec::space_public;
use crate::command_ids;
use crate::context::WorkspaceTransition;
use crate::pane_commands::{window_handler, workspace_gone, workspace_handler, Created};
use crate::spaces::SpaceId;
use crate::Workspace;

/// How long a command waits for the server to create a Space.
const SPACE_CREATE_TIMEOUT: Duration = Duration::from_secs(10);

/// A Space the server has not created yet, and who waits for it.
pub(crate) struct AwaitedSpace {
    local: SpaceId,
    reply: oneshot::Sender<CommandResult>,
    /// Fails the wait when the server does not answer; dropped with the entry.
    _timeout: Task<()>,
}

fn space_ref() -> ResultSchema {
    ResultSchema::object([("space", ResultSchema::any())])
}

fn space_argument() -> ArgSpec {
    ArgSpec::required("space", ArgKind::String, "`space:<uuid>`")
}

fn new_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(command_ids::SPACE_NEW, "Space: New", "Workspace")
        .with_search_terms(&["create space", "new workspace"])
        .with_icon(CommandIcon::Plus)
        .with_access(Access::Change)
        .with_scope(Scope::App)
        .with_result(space_ref())
}

fn switch_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(
        command_ids::SPACE_SWITCH,
        "Space: Switch\u{2026}",
        "Workspace",
    )
    .with_search_terms(&["change space", "go to space"])
    .with_icon(CommandIcon::Folder)
    .with_arg(space_argument())
    .with_access(Access::Change)
    .with_scope(Scope::App)
    .with_result(space_ref())
}

fn join_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(command_ids::SPACE_JOIN, "Space: Join\u{2026}", "Workspace")
        .with_search_terms(&["occupied space", "shared space", "take over"])
        .with_icon(CommandIcon::Folder)
        .with_arg(space_argument())
        .with_access(Access::Change)
        .with_scope(Scope::App)
        .with_result(space_ref())
}

fn rename_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(command_ids::SPACE_RENAME, "Space: Rename", "Workspace")
        .with_icon(CommandIcon::Edit)
        .with_access(Access::Change)
        .with_scope(Scope::Space)
        .with_result(space_ref())
}

fn reorder_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(command_ids::SPACE_REORDER, "Space: Reorder", "Workspace")
        .without_palette_row()
        .with_arg(space_argument())
        .with_arg(ArgSpec::required(
            "index",
            ArgKind::Integer,
            "Zero-based position",
        ))
        .with_access(Access::Change)
        .with_scope(Scope::App)
}

fn save_session_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(
        command_ids::SESSION_SAVE_NOW,
        "Session: Save Now",
        "Workspace",
    )
    .with_search_terms(&["persist tabs", "save workspace"])
    .with_access(Access::Change)
    .with_scope(Scope::App)
}

fn toggle_session_restore_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(
        command_ids::TOGGLE_SESSION_RESTORE,
        "Toggle: Session Restore (applies on next start)",
        "Settings",
    )
    .with_search_terms(&["restore tabs", "reopen tabs on launch"])
    .with_icon(CommandIcon::Check)
    .with_access(Access::Change)
    .with_scope(Scope::App)
}

fn return_to_standalone_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(
        command_ids::RETURN_TO_STANDALONE,
        "Return to Standalone",
        "Workspace",
    )
    .with_search_terms(&["close project", "standalone window"])
    .with_icon(CommandIcon::Folder)
    .with_access(Access::Change)
    .with_scope(Scope::Space)
}

/// The descriptors of the commands [`register_commands`] registers.
pub(crate) fn command_descriptors() -> Vec<CommandDescriptor> {
    vec![
        new_descriptor(),
        switch_descriptor(),
        join_descriptor(),
        rename_descriptor(),
        reorder_descriptor(),
        save_session_descriptor(),
        toggle_session_restore_descriptor(),
        return_to_standalone_descriptor(),
        labonair_git::command_provider::focus_source_control_descriptor(),
        labonair_git::command_provider::open_graph_descriptor(),
    ]
}

/// Register the Space, session and project-scope commands.
pub(crate) fn register_commands(
    commands: &mut Commands,
    workspace: &Entity<Workspace>,
) -> Result<(), CommandRegistryError> {
    let new_workspace = workspace.downgrade();
    commands.register(
        new_descriptor(),
        Rc::new(move |_, cx| {
            let created = new_workspace
                .update(cx, |workspace, cx| workspace.new_space_command(cx))
                .map_err(|_| workspace_gone());
            match created {
                Ok(created) => created.into_task(cx),
                Err(error) => Task::ready(Err(error)),
            }
        }),
    )?;
    commands.register(
        switch_descriptor(),
        workspace_handler(workspace, |workspace, call, cx| {
            let space = workspace.space_with_public_id(space_argument_of(call)?, cx)?;
            workspace.switch_space(space, cx);
            Ok(workspace.space_result(space, cx))
        }),
    )?;
    commands.register(
        join_descriptor(),
        workspace_handler(workspace, |workspace, call, cx| {
            let space = workspace.space_with_public_id(space_argument_of(call)?, cx)?;
            workspace.join_space(space, cx);
            Ok(workspace.space_result(space, cx))
        }),
    )?;
    commands.register(
        rename_descriptor(),
        window_handler(workspace, |workspace, call, window, cx| {
            let space = workspace.space_of_call(call, cx)?;
            workspace.rename_space(space, window, cx);
            Ok(workspace.space_result(space, cx))
        }),
    )?;
    commands.register(
        reorder_descriptor(),
        workspace_handler(workspace, |workspace, call, cx| {
            let space = workspace.space_with_public_id(space_argument_of(call)?, cx)?;
            let index = call
                .args
                .get("index")
                .and_then(Value::as_u64)
                .ok_or_else(|| CommandError::bad_args("`index` must be a non-negative integer"))?
                as usize;
            let shared_id = workspace
                .spaces
                .read(cx)
                .get(space)
                .map(|space| space.shared_id)
                .ok_or_else(|| CommandError::no_target("no such Space"))?;
            workspace
                .server_workspace
                .update(cx, |server, cx| {
                    server.reorder_space(shared_id, index as u32, cx)
                })
                .detach();
            Ok(Value::Null)
        }),
    )?;
    commands.register(
        save_session_descriptor(),
        workspace_handler(workspace, |workspace, _, cx| {
            workspace.save_session_now(cx);
            Ok(Value::Null)
        }),
    )?;
    commands.register(
        toggle_session_restore_descriptor(),
        Rc::new(|_, cx| {
            toggle_session_restore(cx);
            Task::ready(Ok(Value::Null))
        }),
    )?;
    commands.register(
        return_to_standalone_descriptor(),
        workspace_handler(workspace, |workspace, _, cx| {
            workspace.apply_transition(WorkspaceTransition::ReturnToStandalone, cx);
            Ok(Value::Null)
        }),
    )?;
    commands.register(
        labonair_git::command_provider::open_graph_descriptor(),
        workspace_handler(workspace, |workspace, _, cx| {
            workspace.open_git_graph_tab(cx);
            Ok(Value::Null)
        }),
    )?;
    commands.register(
        labonair_git::command_provider::focus_source_control_descriptor(),
        workspace_handler(workspace, |workspace, _, cx| {
            workspace.docks.open_panel("source-control", cx);
            Ok(Value::Null)
        }),
    )
}

fn space_argument_of(call: &Call) -> Result<&str, CommandError> {
    call.args
        .get("space")
        .and_then(Value::as_str)
        .ok_or_else(|| CommandError::bad_args("missing argument `space`"))
}

/// Flip `general.sessionRestore`; read once at the next start.
fn toggle_session_restore(cx: &mut App) {
    use labonair_settings::SettingsStore;
    if !cx.has_global::<SettingsStore>() {
        return;
    }
    let _ = cx.global_mut::<SettingsStore>().update_user_settings(|c| {
        c.general.session_restore = Some(!c.general.session_restore.unwrap_or(true));
    });
}

impl Workspace {
    /// Create a Space. With shared storage the server names it, so the answer
    /// waits until the new Space is open.
    fn new_space_command(&mut self, cx: &mut Context<Self>) -> Created {
        let shared = self.shared.phase.is_ready();
        let space = self.create_space_standalone(cx);
        if !shared {
            return Created::Ready(self.space_result(space, cx));
        }
        let (reply, receiver) = oneshot::channel();
        let timeout = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SPACE_CREATE_TIMEOUT).await;
            this.update(cx, |this, _| {
                this.fail_created_space(
                    space,
                    CommandError::failed("the Space did not open within the time limit"),
                )
            })
            .ok();
        });
        self.shared.sync.created_spaces.push(AwaitedSpace {
            local: space,
            reply,
            _timeout: timeout,
        });
        Created::Pending(receiver)
    }

    /// Answer the command that created `space`, now that it is open.
    pub(crate) fn resolve_created_space(&mut self, space: SpaceId, cx: &mut Context<Self>) {
        let waiting = &mut self.shared.sync.created_spaces;
        if let Some(index) = waiting.iter().position(|awaited| awaited.local == space) {
            let awaited = waiting.remove(index);
            let _ = awaited.reply.send(Ok(self.space_result(space, cx)));
        }
    }

    /// End the wait for `space` with `error`.
    pub(crate) fn fail_created_space(&mut self, space: SpaceId, error: CommandError) {
        let waiting = &mut self.shared.sync.created_spaces;
        if let Some(index) = waiting.iter().position(|awaited| awaited.local == space) {
            let _ = waiting.remove(index).reply.send(Err(error));
        }
    }

    /// The Space with this public id; only Spaces with public ids can be named.
    fn space_with_public_id(&self, id: &str, cx: &App) -> Result<SpaceId, CommandError> {
        if !self.shared.phase.is_ready() {
            return Err(CommandError::unavailable(
                "Spaces have no public ids while shared storage is unavailable",
            ));
        }
        self.spaces
            .read(cx)
            .spaces()
            .iter()
            .find(|space| space_public(space.shared_id) == id)
            .map(|space| space.id)
            .ok_or_else(|| CommandError::no_target("no such Space"))
    }

    /// The Space a resolved call acts on. Without shared storage a Space has
    /// no public id and the open Space is the only one a target can mean.
    pub(crate) fn space_of_call(&self, call: &Call, cx: &App) -> Result<SpaceId, CommandError> {
        match call.target.space.as_deref() {
            Some(id) => self.space_with_public_id(id, cx),
            None => Ok(self.spaces.read(cx).active_id()),
        }
    }

    fn space_result(&self, space: SpaceId, cx: &App) -> Value {
        json!({ "space": self.space_id_of(space, cx) })
    }
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;
    use labonair_commands_core::{Actor, CommandErrorCode, CommandTarget};
    use serde_json::json;

    use super::*;
    use crate::command_test_support::{install, open_terminal, run};
    use crate::test_fixture::Fixture;

    fn space_count(fixture: &Fixture, cx: &mut gpui::VisualTestContext) -> usize {
        fixture
            .workspace
            .read_with(cx, |ws, cx| ws.spaces.read(cx).len())
    }

    fn user(
        cx: &mut gpui::VisualTestContext,
        id: labonair_commands_core::CommandId,
        args: Value,
    ) -> Result<Value, CommandError> {
        run(cx, id, args, Actor::User, CommandTarget::default())
    }

    #[gpui::test]
    fn space_new_returns_the_space_id(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        let before = space_count(&fixture, cx);
        let result = user(cx, command_ids::SPACE_NEW, Value::Null).unwrap();
        assert_eq!(space_count(&fixture, cx), before + 1);
        let created = fixture.workspace.read_with(cx, |ws, cx| {
            let spaces = ws.spaces.read(cx);
            let newest = spaces.spaces().last().unwrap();
            space_public(newest.shared_id)
        });
        assert_eq!(result, json!({"space": created}));
    }

    #[gpui::test]
    fn a_space_the_server_does_not_open_fails_the_waiting_command(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        let (space, created) = fixture.workspace.update(cx, |ws, cx| {
            let created = ws.new_space_command(cx);
            (ws.spaces.read(cx).spaces().last().unwrap().id, created)
        });
        let Created::Pending(mut receiver) = created else {
            panic!("shared storage is ready in the fixture");
        };
        fixture.workspace.update(cx, |ws, _| {
            ws.fail_created_space(space, CommandError::failed("no server"))
        });
        let error = receiver.try_recv().unwrap().unwrap_err();
        assert_eq!(error.code, CommandErrorCode::Failed);
    }

    #[gpui::test]
    fn space_switch_to_an_unknown_space_is_no_target(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        let error = user(
            cx,
            command_ids::SPACE_SWITCH,
            json!({"space": "space:unknown"}),
        )
        .unwrap_err();
        assert_eq!(error.code, CommandErrorCode::NoTarget);
        let error = user(cx, command_ids::SPACE_SWITCH, Value::Null).unwrap_err();
        assert_eq!(error.code, CommandErrorCode::BadArgs);
    }

    #[gpui::test]
    fn space_switch_and_join_name_the_open_space(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        let active = fixture.workspace.read_with(cx, |ws, cx| {
            let spaces = ws.spaces.read(cx);
            space_public(spaces.get(spaces.active_id()).unwrap().shared_id)
        });
        for id in [command_ids::SPACE_SWITCH, command_ids::SPACE_JOIN] {
            let result = user(cx, id, json!({"space": active})).unwrap();
            assert_eq!(result, json!({"space": active}));
        }
    }

    #[gpui::test]
    fn space_rename_names_the_target_space(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        let result = user(cx, command_ids::SPACE_RENAME, Value::Null).unwrap();
        let active = fixture.workspace.read_with(cx, |ws, cx| {
            let spaces = ws.spaces.read(cx);
            (
                spaces.active_id(),
                space_public(spaces.get(spaces.active_id()).unwrap().shared_id),
            )
        });
        assert_eq!(result, json!({"space": active.1}));
        assert_eq!(
            fixture.workspace.read_with(cx, |ws, _| ws.spaces_ui.rename),
            Some(active.0)
        );
    }

    #[gpui::test]
    fn session_and_project_scope_commands_run(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        open_terminal(&fixture, cx);
        for id in [
            command_ids::SESSION_SAVE_NOW,
            command_ids::TOGGLE_SESSION_RESTORE,
            command_ids::RETURN_TO_STANDALONE,
            labonair_git::command_provider::FOCUS_SOURCE_CONTROL,
        ] {
            let result = user(cx, id, Value::Null).unwrap_or_else(|error| panic!("{id}: {error}"));
            assert_eq!(result, Value::Null, "{id}");
        }
    }

    #[test]
    fn workspace_commands_have_expected_names_and_sections() {
        let descriptors = command_descriptors();
        assert_eq!(descriptors.len(), 10);
        for (id, section) in [
            (command_ids::SPACE_NEW, "Workspace"),
            (command_ids::SPACE_SWITCH, "Workspace"),
            (command_ids::SPACE_JOIN, "Workspace"),
            (command_ids::SPACE_RENAME, "Workspace"),
            (command_ids::SPACE_REORDER, "Workspace"),
            (command_ids::SESSION_SAVE_NOW, "Workspace"),
            (command_ids::TOGGLE_SESSION_RESTORE, "Settings"),
            (command_ids::RETURN_TO_STANDALONE, "Workspace"),
            (
                labonair_git::command_provider::open_graph_descriptor().id,
                "Source Control",
            ),
        ] {
            let descriptor = descriptors.iter().find(|d| d.id == id).unwrap();
            assert_eq!(descriptor.section, section, "{id}");
            assert!(descriptor.contexts.is_empty(), "{id} is global");
        }
    }
}
