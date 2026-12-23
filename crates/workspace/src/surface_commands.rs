// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

use std::path::PathBuf;

use gpui::{Context, Entity};
use labonair_commands::{Call, Commands};
use labonair_commands_core::{
    Access, Actor, ArgKind, ArgSpec, CommandDescriptor, CommandError, CommandIcon, CommandId,
    CommandRegistryError, CommandResult, ResultSchema, Scope,
};
use serde_json::Value;

use crate::command_args::absolute_path;
use crate::command_ids;
use crate::pane_commands::{window_handler, workspace_handler};
use crate::{Workspace, WorkspaceEvent};

impl Workspace {
    /// Ask the shell to toggle the workspace search overlay.
    pub(crate) fn request_search_toggle(&self, cx: &mut Context<Self>) {
        cx.emit(WorkspaceEvent::ToggleSearch);
    }

    /// Ask the shell to toggle the file finder.
    pub(crate) fn request_file_finder_toggle(&self, cx: &mut Context<Self>) {
        cx.emit(WorkspaceEvent::ToggleFileFinder);
    }
}

fn project_path_argument() -> ArgSpec {
    ArgSpec::optional(
        "path",
        ArgKind::String,
        "Absolute project directory; absent asks",
    )
}

fn open_project_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(command_ids::OPEN_PROJECT, "Open Project…", "Workspace")
        .with_search_terms(&["open folder", "project directory"])
        .with_icon(CommandIcon::Folder)
        .with_arg(project_path_argument())
        .with_access(Access::Change)
        .with_scope(Scope::App)
}

fn new_project_space_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(
        command_ids::NEW_PROJECT_SPACE,
        "New Space from Folder…",
        "Workspace",
    )
    .with_search_terms(&["project space", "folder in new space"])
    .with_icon(CommandIcon::Folder)
    .with_arg(project_path_argument())
    .with_access(Access::Change)
    .with_scope(Scope::App)
}

fn open_recent_project_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(
        command_ids::OPEN_RECENT_PROJECT,
        "Open Recent Project",
        "Workspace",
    )
    .with_arg(ArgSpec::required(
        "path",
        ArgKind::String,
        "Absolute path of a saved recent project",
    ))
    .with_access(Access::Change)
    .with_scope(Scope::App)
    .with_result(ResultSchema::none())
    .without_palette_row()
}

fn set_dock_visible_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(command_ids::SET_DOCK_VISIBLE, "Set Dock Visibility", "View")
        .with_arg(ArgSpec::required(
            "dock",
            ArgKind::String,
            "Registered panel name",
        ))
        .with_arg(ArgSpec::required(
            "visible",
            ArgKind::Boolean,
            "Whether the panel's dock should be open",
        ))
        .with_access(Access::Change)
        .with_scope(Scope::App)
        .with_result(ResultSchema::none())
        .without_palette_row()
}

fn move_dock_panel_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(command_ids::MOVE_DOCK_PANEL, "Move Dock Panel", "View")
        .with_arg(ArgSpec::required(
            "dock",
            ArgKind::String,
            "Registered panel name",
        ))
        .with_arg(ArgSpec::required(
            "position",
            ArgKind::String,
            "Destination dock: left, right, or bottom",
        ))
        .with_access(Access::Change)
        .with_scope(Scope::App)
        .with_result(ResultSchema::none())
        .without_palette_row()
}

fn set_dock_toggle_visible_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(
        command_ids::SET_DOCK_TOGGLE_VISIBLE,
        "Set Dock Toggle Visibility",
        "View",
    )
    .with_arg(ArgSpec::required(
        "dock",
        ArgKind::String,
        "Registered panel name",
    ))
    .with_arg(ArgSpec::required(
        "visible",
        ArgKind::Boolean,
        "Whether its status-bar toggle is visible",
    ))
    .with_access(Access::Change)
    .with_scope(Scope::App)
    .with_result(ResultSchema::none())
    .without_palette_row()
}

fn search_toggle_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(command_ids::SEARCH_TOGGLE, "Find in Current Pane", "Search")
        .with_search_terms(&["search text", "find text", "search in file"])
        .with_default_binding("cmd-f", None)
        .with_icon(CommandIcon::Search)
        .with_access(Access::Change)
        .with_scope(Scope::Window)
}

fn sidebar_toggle_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(command_ids::SIDEBAR_TOGGLE, "Toggle Sidebar", "View")
        .with_search_terms(&["explorer", "file tree", "sidebar"])
        .with_default_binding("cmd-b", None)
        .with_icon(CommandIcon::PanelLeft)
        .with_access(Access::Change)
        .with_scope(Scope::App)
}

fn snippets_panel_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(
        command_ids::SNIPPETS_OPEN_PANEL,
        "Open Snippets Panel",
        "Snippets",
    )
    .with_icon(CommandIcon::Command)
    .with_access(Access::Change)
    .with_scope(Scope::App)
}

fn open_project_json_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(
        CommandId::new("settings::OpenProjectJson"),
        "Open Project Settings (.labonair/settings.json)",
        "Application",
    )
    .with_search_terms(&["project configuration", "workspace settings"])
    .with_icon(CommandIcon::Edit)
    .with_access(Access::Change)
    .with_scope(Scope::App)
}

fn open_user_json_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(
        CommandId::new("settings::OpenUserJson"),
        "Open Settings (JSON)",
        "Application",
    )
    .with_search_terms(&["settings file", "configuration file"])
    .with_icon(CommandIcon::Edit)
    .with_access(Access::Change)
    .with_scope(Scope::App)
}

fn show_status_bar_item_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(
        labonair_commands_core::CommandId::new("view::ShowStatusBarItem"),
        "Statusbar: Show Hidden Item",
        "View",
    )
    .with_icon(CommandIcon::Eye)
    .with_arg(ArgSpec::required(
        "item",
        ArgKind::String,
        "Registered status-bar item id",
    ))
    .with_access(Access::Change)
    .with_scope(Scope::App)
    .with_result(labonair_commands_core::ResultSchema::none())
}

pub(crate) fn command_descriptors() -> Vec<CommandDescriptor> {
    vec![
        open_project_descriptor(),
        new_project_space_descriptor(),
        open_recent_project_descriptor(),
        set_dock_visible_descriptor(),
        move_dock_panel_descriptor(),
        set_dock_toggle_visible_descriptor(),
        labonair_editor::command_provider::open_file_descriptor(),
        search_toggle_descriptor(),
        sidebar_toggle_descriptor(),
        snippets_panel_descriptor(),
        show_status_bar_item_descriptor(),
        labonair_hosts::command_provider::open_descriptor(),
        open_project_json_descriptor(),
        open_user_json_descriptor(),
    ]
}

pub(crate) fn register_commands(
    commands: &mut Commands,
    workspace: &Entity<Workspace>,
) -> Result<(), CommandRegistryError> {
    commands.register(
        open_project_descriptor(),
        workspace_handler(workspace, open_project),
    )?;
    commands.register(
        new_project_space_descriptor(),
        workspace_handler(workspace, new_project_space),
    )?;
    commands.register(
        open_recent_project_descriptor(),
        workspace_handler(workspace, open_recent_project),
    )?;
    commands.register(
        set_dock_visible_descriptor(),
        workspace_handler(workspace, set_dock_visible),
    )?;
    commands.register(
        move_dock_panel_descriptor(),
        workspace_handler(workspace, move_dock_panel),
    )?;
    commands.register(
        set_dock_toggle_visible_descriptor(),
        workspace_handler(workspace, set_dock_toggle_visible),
    )?;
    commands.register(
        labonair_editor::command_provider::open_file_descriptor(),
        window_handler(workspace, open_file),
    )?;
    commands.register(
        search_toggle_descriptor(),
        workspace_handler(workspace, |workspace, _, cx| {
            workspace.request_search_toggle(cx);
            Ok(Value::Null)
        }),
    )?;
    commands.register(
        sidebar_toggle_descriptor(),
        workspace_handler(workspace, |workspace, _, cx| {
            let position = workspace.docks.primary();
            workspace.docks.dock_mut(position).toggle_open();
            workspace.docks.persist(cx);
            cx.notify();
            Ok(Value::Null)
        }),
    )?;
    commands.register(
        snippets_panel_descriptor(),
        workspace_handler(workspace, |workspace, _, cx| {
            workspace.docks.open_panel("snippets", cx);
            Ok(Value::Null)
        }),
    )?;
    commands.register(
        labonair_hosts::command_provider::open_descriptor(),
        workspace_handler(workspace, |workspace, _, cx| {
            workspace.open_hosts_settings(cx);
            Ok(Value::Null)
        }),
    )?;
    commands.register(
        open_project_json_descriptor(),
        window_handler(workspace, |workspace, _, window, cx| {
            workspace.open_or_create_project_settings(window, cx);
            Ok(Value::Null)
        }),
    )?;
    commands.register(
        open_user_json_descriptor(),
        window_handler(workspace, |workspace, _, window, cx| {
            workspace.open_or_create_user_settings_json(window, cx);
            Ok(Value::Null)
        }),
    )?;
    commands.register(
        show_status_bar_item_descriptor(),
        workspace_handler(workspace, |workspace, call, cx| {
            let item = call
                .args
                .get("item")
                .and_then(Value::as_str)
                .ok_or_else(|| CommandError::bad_args("item is required"))?;
            if workspace.status_items.registry().get(item).is_none() {
                return Err(CommandError::no_target(format!(
                    "status-bar item not found: {item}"
                )));
            }
            workspace.status_items.show(&workspace.tokio, item, cx);
            Ok(Value::Null)
        }),
    )?;
    Ok(())
}

fn path_argument(call: &Call) -> Result<Option<PathBuf>, CommandError> {
    call.args
        .get("path")
        .and_then(Value::as_str)
        .map(absolute_path)
        .transpose()
}

fn without_path(call: &Call) -> Result<(), CommandError> {
    match call.actor {
        Actor::User => Ok(()),
        Actor::Automation => Err(CommandError::bad_args("`path` is required")),
    }
}

fn open_project(
    workspace: &mut Workspace,
    call: &Call,
    cx: &mut Context<Workspace>,
) -> CommandResult {
    match path_argument(call)? {
        Some(path) if path.is_dir() => {
            workspace.open_project_in_place(path, cx);
            Ok(Value::Null)
        }
        Some(path) => Err(CommandError::no_target(format!(
            "`{}` is not a directory",
            path.display()
        ))),
        None => {
            without_path(call)?;
            workspace.request_open_project(cx);
            Ok(Value::Null)
        }
    }
}

fn new_project_space(
    workspace: &mut Workspace,
    call: &Call,
    cx: &mut Context<Workspace>,
) -> CommandResult {
    match path_argument(call)? {
        Some(path) if path.is_dir() => {
            workspace.create_space_from_project(path, cx);
            Ok(Value::Null)
        }
        Some(path) => Err(CommandError::no_target(format!(
            "`{}` is not a directory",
            path.display()
        ))),
        None => {
            without_path(call)?;
            workspace.request_new_project_space(cx);
            Ok(Value::Null)
        }
    }
}

fn open_recent_project(
    workspace: &mut Workspace,
    call: &Call,
    cx: &mut Context<Workspace>,
) -> CommandResult {
    let path = call
        .args
        .get("path")
        .and_then(Value::as_str)
        .ok_or_else(|| CommandError::bad_args("`path` is required"))
        .and_then(absolute_path)?;
    if !path.is_dir()
        || !workspace
            .spaces_ui
            .recent_projects
            .entries()
            .iter()
            .any(|project| project.root == path)
    {
        return Err(CommandError::no_target(format!(
            "`{}` is not an available recent project",
            path.display()
        )));
    }
    workspace.open_or_create_project_space(path, cx);
    Ok(Value::Null)
}

fn set_dock_visible(
    workspace: &mut Workspace,
    call: &Call,
    cx: &mut Context<Workspace>,
) -> CommandResult {
    let dock = call
        .args
        .get("dock")
        .and_then(Value::as_str)
        .ok_or_else(|| CommandError::bad_args("`dock` is required"))?;
    let visible = call
        .args
        .get("visible")
        .and_then(Value::as_bool)
        .ok_or_else(|| CommandError::bad_args("`visible` is required"))?;
    if workspace.docks.dock_of_panel(dock).is_none() {
        return Err(CommandError::no_target(format!(
            "dock panel not found: {dock}"
        )));
    }
    workspace.docks.set_visible(dock, visible, cx);
    Ok(Value::Null)
}

fn move_dock_panel(
    workspace: &mut Workspace,
    call: &Call,
    cx: &mut Context<Workspace>,
) -> CommandResult {
    let dock = call
        .args
        .get("dock")
        .and_then(Value::as_str)
        .ok_or_else(|| CommandError::bad_args("`dock` is required"))?;
    let position_slug = call
        .args
        .get("position")
        .and_then(Value::as_str)
        .ok_or_else(|| CommandError::bad_args("`position` is required"))?;
    let position = crate::dock::position_from_slug(position_slug)
        .ok_or_else(|| CommandError::bad_args("`position` must be left, right, or bottom"))?;
    if workspace.docks.dock_of_panel(dock).is_none() {
        return Err(CommandError::no_target(format!(
            "dock panel not found: {dock}"
        )));
    }
    if !workspace.docks.move_panel(dock, position, cx) {
        return Err(CommandError::no_target(format!(
            "dock panel cannot move to {}",
            crate::dock::position_slug(position)
        )));
    }
    workspace.docks.persist(cx);
    cx.notify();
    Ok(Value::Null)
}

fn set_dock_toggle_visible(
    workspace: &mut Workspace,
    call: &Call,
    cx: &mut Context<Workspace>,
) -> CommandResult {
    let dock = call
        .args
        .get("dock")
        .and_then(Value::as_str)
        .ok_or_else(|| CommandError::bad_args("`dock` is required"))?;
    let visible = call
        .args
        .get("visible")
        .and_then(Value::as_bool)
        .ok_or_else(|| CommandError::bad_args("`visible` is required"))?;
    if workspace.docks.dock_of_panel(dock).is_none() {
        return Err(CommandError::no_target(format!(
            "dock panel not found: {dock}"
        )));
    }
    crate::status_items_state::set_panel_toggle_visible(
        &workspace.tokio,
        dock.to_owned(),
        visible,
        cx,
    );
    Ok(Value::Null)
}

fn open_file(
    workspace: &mut Workspace,
    call: &Call,
    window: &mut gpui::Window,
    cx: &mut Context<Workspace>,
) -> CommandResult {
    match path_argument(call)? {
        Some(path) if path.is_file() => {
            workspace.open_file(path.to_string_lossy().into_owned(), false, window, cx);
            Ok(Value::Null)
        }
        Some(path) => Err(CommandError::no_target(format!(
            "`{}` is not a file",
            path.display()
        ))),
        None => {
            without_path(call)?;
            workspace.request_file_finder_toggle(cx);
            Ok(Value::Null)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use gpui::{AppContext as _, TestAppContext};
    use labonair_commands::Commands;
    use labonair_commands_core::{Access, Actor, CommandErrorCode, CommandTarget, Scope};
    use serde_json::json;

    use super::*;
    use crate::command_test_support::{install, run};
    use crate::test_fixture::Fixture;

    fn user(
        cx: &mut gpui::VisualTestContext,
        id: labonair_commands_core::CommandId,
        args: Value,
    ) -> CommandResult {
        run(cx, id, args, Actor::User, CommandTarget::default())
    }

    fn automation(
        cx: &mut gpui::VisualTestContext,
        id: labonair_commands_core::CommandId,
        args: Value,
    ) -> CommandResult {
        run(cx, id, args, Actor::Automation, CommandTarget::default())
    }

    fn descriptor_of(
        cx: &mut gpui::VisualTestContext,
        id: labonair_commands_core::CommandId,
    ) -> Option<CommandDescriptor> {
        cx.cx
            .update(|app| app.global::<Commands>().descriptor(id).cloned())
    }

    #[gpui::test]
    fn open_project_with_a_path_opens_it(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        cx.cx.update(|app| {
            app.set_global(labonair_settings::SettingsStore::new(
                fixture.dirs.config.join("settings.json"),
            ));
        });
        let dir =
            std::env::temp_dir().join(format!("labonair-open-project-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (active_before, space_count_before) = fixture.workspace.read_with(cx, |ws, cx| {
            let spaces = ws.spaces.read(cx);
            (spaces.active_id(), spaces.len())
        });
        let result = user(cx, command_ids::OPEN_PROJECT, json!({"path": dir}));
        let (active_after, space_count_after, opened_in_active_space) =
            fixture.workspace.read_with(cx, |ws, cx| {
                let spaces = ws.spaces.read(cx);
                (
                    spaces.active_id(),
                    spaces.len(),
                    spaces
                        .active()
                        .is_some_and(|space| space.identity.project_root() == Some(dir.as_path())),
                )
            });
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(result.unwrap(), Value::Null);
        assert_eq!(active_after, active_before);
        assert_eq!(space_count_after, space_count_before);
        assert!(opened_in_active_space);
    }

    #[gpui::test]
    fn open_project_without_a_path_is_bad_args_for_automation(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        let error = automation(cx, command_ids::OPEN_PROJECT, Value::Null).unwrap_err();
        assert_eq!(error.code, CommandErrorCode::BadArgs);
        assert!(error.to_string().contains("`path` is required"));
    }

    #[gpui::test]
    fn open_project_with_a_relative_path_is_bad_args(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        let error = user(cx, command_ids::OPEN_PROJECT, json!({"path": "relative"})).unwrap_err();
        assert_eq!(error.code, CommandErrorCode::BadArgs);
    }

    #[gpui::test]
    fn new_project_space_is_a_registered_command(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        let descriptor =
            descriptor_of(cx, command_ids::NEW_PROJECT_SPACE).expect("registered command");
        assert_eq!(descriptor.scope, Scope::App);
        assert_eq!(descriptor.access, Access::Change);
        assert_eq!(
            user(cx, command_ids::NEW_PROJECT_SPACE, Value::Null).unwrap(),
            Value::Null
        );
    }

    #[gpui::test]
    fn show_status_bar_item_shows_the_item(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        let theme = cx.cx.update(|app| {
            app.new(|_| labonair_theme::ThemeStore::new(gpui::WindowAppearance::Dark))
        });
        let registration = cx
            .cx
            .update(|app| crate::cwd_status_item::registration(&fixture.workspace, &theme, app));
        fixture.workspace.update(cx, |workspace, _| {
            workspace.status_items.registry_mut().register(registration);
            let mut hidden = HashMap::new();
            hidden.insert(
                "cwd".to_string(),
                labonair_panel::StatusPlacement {
                    side: labonair_panel::StatusSide::Left,
                    hidden: true,
                },
            );
            workspace.status_items.registry_mut().set_overrides(hidden);
        });

        assert!(fixture.workspace.read_with(cx, |workspace, _| workspace
            .status_items
            .registry()
            .is_hidden("cwd")));
        assert_eq!(
            user(
                cx,
                labonair_commands_core::CommandId::new("view::ShowStatusBarItem"),
                json!({"item": "cwd"}),
            )
            .unwrap(),
            Value::Null
        );
        assert!(!fixture.workspace.read_with(cx, |workspace, _| workspace
            .status_items
            .registry()
            .is_hidden("cwd")));
    }

    #[gpui::test]
    fn editor_open_file_without_a_path_is_bad_args_for_automation(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        let open_file = labonair_editor::command_ids::OPEN_FILE;
        let error = automation(cx, open_file, Value::Null).unwrap_err();
        assert_eq!(error.code, CommandErrorCode::BadArgs);
        assert_eq!(user(cx, open_file, Value::Null).unwrap(), Value::Null);
    }

    #[gpui::test]
    fn search_toggle_is_a_registered_command(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        let descriptor = descriptor_of(cx, command_ids::SEARCH_TOGGLE).expect("registered command");
        assert_eq!(descriptor.scope, Scope::Window);
        assert_eq!(
            user(cx, command_ids::SEARCH_TOGGLE, Value::Null).unwrap(),
            Value::Null
        );
    }
}
