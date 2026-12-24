// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The commands the workspace executes through `Commands` (ADR 0005): the
//! descriptors and handlers of its panes, tabs, Spaces, session, opening
//! surfaces, Git/Diff commands and closes.

use gpui::Entity;
use labonair_commands::Commands;
use labonair_commands_core::{CommandDescriptor, CommandRegistryError};
use std::rc::Rc;

use crate::{
    close_commands, editor_commands, git_diff_commands, pane_commands, query_commands,
    space_commands, surface_commands, tab_commands, view_toggle_commands, Workspace,
};

/// The descriptors of the commands [`register_commands`] registers.
pub fn command_descriptors() -> Vec<CommandDescriptor> {
    pane_commands::command_descriptors()
        .into_iter()
        .chain(tab_commands::command_descriptors())
        .chain(space_commands::command_descriptors())
        .chain(query_commands::command_descriptors())
        .chain(close_commands::command_descriptors())
        .chain(surface_commands::command_descriptors())
        .chain(editor_commands::command_descriptors())
        .chain(git_diff_commands::command_descriptors())
        .chain(view_toggle_commands::command_descriptors())
        .chain(labonair_sftp_ui::command_provider::command_descriptors())
        .collect()
}

/// Register the commands the workspace executes through `Commands`.
pub fn register_commands(
    commands: &mut Commands,
    workspace: &Entity<Workspace>,
) -> Result<(), CommandRegistryError> {
    pane_commands::register_commands(commands, workspace)?;
    tab_commands::register_commands(commands, workspace)?;
    space_commands::register_commands(commands, workspace)?;
    query_commands::register_commands(commands, workspace)?;
    close_commands::register_commands(commands, workspace)?;
    surface_commands::register_commands(commands, workspace)?;
    editor_commands::register_editor_commands(commands, workspace)?;
    git_diff_commands::register_commands(commands, workspace)?;
    view_toggle_commands::register_commands(commands)?;
    labonair_sftp_ui::command_provider::register_commands(
        commands,
        Rc::new(crate::sftp_commands::WorkspaceSftpCommandHost::new(
            workspace.clone(),
        )),
    )
}

#[cfg(test)]
mod tests {
    use crate::view_toggle_commands;
    use labonair_commands::Commands;
    use labonair_commands_core::{Access, Actor, CommandId, CommandTarget, Scope};

    const TOGGLE_IDS: [&str; 27] = [
        "view::ToggleZenMode",
        "view::ToggleZenModeStatusbar",
        "view::ToggleDimInactivePanes",
        "view::TogglePaneHighlight",
        "view::ToggleReduceMotion",
        "view::ToggleTranslucentSurfaces",
        "editor::ToggleRelativeLineNumbers",
        "editor::ToggleIndentGuides",
        "editor::ToggleStickyContext",
        "editor::ToggleBracketMatching",
        "editor::ToggleGitGutter",
        "editor::ToggleGitBlame",
        "editor::ToggleDiagnostics",
        "editor::ToggleErrorLens",
        "editor::ToggleSemanticTokens",
        "editor::ToggleFormatOnSave",
        "editor::ToggleAutoSave",
        "editor::ToggleTrimTrailingWhitespace",
        "terminal::ToggleCopyOnSelect",
        "terminal::ToggleRightClickPastes",
        "terminal::ToggleBell",
        "terminal::ToggleConfirmClose",
        "editor::ToggleWordWrap",
        "editor::ToggleLineNumbers",
        "terminal::ToggleCursorBlink",
        "editor::ToggleVimMode",
        "editor::ToggleHelixMode",
    ];

    #[test]
    fn the_public_toggle_command_ids_stay_described_once_as_app_changes() {
        let descriptors = super::command_descriptors()
            .into_iter()
            .chain(labonair_editor_ui::settings_commands::command_descriptors())
            .chain(labonair_terminal::settings_commands::command_descriptors())
            .collect::<Vec<_>>();
        for id in TOGGLE_IDS {
            let matching = descriptors
                .iter()
                .filter(|descriptor| descriptor.id.to_string() == id)
                .collect::<Vec<_>>();
            assert_eq!(matching.len(), 1, "{id} must be described exactly once");
            assert_eq!(matching[0].access, Access::Change, "{id}");
            assert_eq!(matching[0].scope, Scope::App, "{id}");
        }
    }

    #[gpui::test]
    fn every_public_toggle_command_flips_its_setting(cx: &mut gpui::TestAppContext) {
        let directory = std::env::temp_dir().join(format!(
            "labonair-workspace-toggles-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&directory).expect("create settings directory");
        let path = directory.join(labonair_settings_json::config_file::CONFIG_FILE);
        std::fs::write(&path, "{}\n").expect("create settings file");
        let mut commands = Commands::default();
        view_toggle_commands::register_commands(&mut commands).expect("register view toggles");
        labonair_editor_ui::settings_commands::register_commands(&mut commands)
            .expect("register editor toggles");
        labonair_terminal::settings_commands::register_commands(&mut commands)
            .expect("register terminal toggles");
        cx.update(|cx| {
            crate::test_fixture::install_settings_store(cx, path);
            cx.set_global(commands);
        });

        for id in TOGGLE_IDS {
            let id = CommandId::new(id);
            let state = |cx: &mut gpui::TestAppContext| {
                cx.update(|cx| {
                    cx.global::<Commands>()
                        .toggle_state(id, cx)
                        .expect("toggle state is readable")
                })
            };
            let before = state(cx);
            let (sender, receiver) = std::sync::mpsc::channel();
            cx.update(|cx| {
                let task = labonair_commands::dispatch(
                    cx,
                    id,
                    serde_json::Value::Null,
                    Actor::User,
                    CommandTarget::default(),
                );
                cx.spawn(async move |_| {
                    let _ = sender.send(task.await);
                })
                .detach();
            });
            cx.run_until_parked();
            assert_eq!(
                receiver
                    .try_recv()
                    .expect("command answered")
                    .expect("toggle command succeeds"),
                serde_json::Value::Null,
                "{id:?}"
            );
            assert_ne!(before, state(cx), "{id:?}");
        }
        std::fs::remove_dir_all(directory).expect("remove settings directory");
    }
}
