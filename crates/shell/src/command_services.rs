// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The services the shell hands to the command dispatcher: the main window,
//! the SSH host access policy and the sink for failed user commands.

use std::rc::Rc;

use gpui::{AnyWindowHandle, App, BorrowAppContext as _, Entity, Task};
use labonair_command_palette::command_provider::PaletteHandlers;
use labonair_commands::{CommandServices, Commands, ErrorSink, HostAccessSource};
use labonair_commands_core::HostAccess;
use labonair_notifications::{notification_center, Notification};
use labonair_persistence::Database;
use labonair_workspace::{Workspace, WorkspaceTargets};

/// Reads the host policy from the hosts table on every dispatch, so a change
/// made while the app runs applies to the next call.
struct DatabaseHostAccess {
    database: Database,
}

pub(crate) struct CommandInstall {
    pub main_window: AnyWindowHandle,
    pub database: Database,
    pub workspace: Entity<Workspace>,
    pub git_panel: Entity<labonair_panel_scm::GitPanelView>,
    pub git_graph: Entity<labonair_panel_git_graph::GitGraphView>,
    pub theme: Entity<labonair_theme::ThemeStore>,
    pub updater: Entity<labonair_updater_ui::UpdaterView>,
    pub onboarding_open: labonair_onboarding::command_provider::OpenHandler,
    pub palette: PaletteHandlers,
    pub open_host_picker: labonair_workspace::command_provider::HostPicker,
    pub host_manager: Entity<labonair_hosts_ui::HostManagerView>,
    pub transfers: Entity<labonair_transfers_ui::TransfersView>,
}

impl HostAccessSource for DatabaseHostAccess {
    fn snapshot(&self, cx: &App) -> Task<Result<HostAccess, String>> {
        let database = self.database.clone();
        cx.background_executor().spawn(async move {
            let rows = labonair_hosts::store::agent_access_rows(&database)?;
            Ok(HostAccess::restricted(rows.known, rows.blocked))
        })
    }
}

pub(crate) fn install(cx: &mut App, install: CommandInstall) {
    let CommandInstall {
        main_window,
        database,
        workspace,
        git_panel,
        git_graph,
        theme,
        updater,
        onboarding_open,
        palette,
        open_host_picker,
        host_manager,
        transfers,
    } = install;
    let mut commands = cx.try_global::<Commands>().cloned().unwrap_or_default();
    if let Err(error) = labonair_workspace::register_commands(&mut commands, &workspace) {
        panic!("invalid workspace commands: {error}");
    }
    if let Err(error) =
        labonair_workspace::command_provider::register_forwards_commands(&mut commands, &workspace)
    {
        panic!("invalid port-forward commands: {error}");
    }
    if let Err(error) =
        labonair_panel_git_graph::command_provider::register_commands(&mut commands, &git_graph)
    {
        panic!("invalid Git Graph commands: {error}");
    }
    if let Err(error) = labonair_panel_scm::command_provider::register_commands(
        &mut commands,
        Rc::new(labonair_panel_scm::command_provider::PanelGitCommandHost::new(git_panel)),
    ) {
        panic!("invalid Git commands: {error}");
    }
    if let Err(error) = labonair_terminal::command_provider::register_commands(
        &mut commands,
        labonair_workspace::command_provider::terminal_host(&workspace),
        labonair_workspace::command_provider::terminal_app_host(&workspace),
    ) {
        panic!("invalid terminal commands: {error}");
    }
    if let Err(error) = labonair_terminal::settings_commands::register_commands(&mut commands) {
        panic!("invalid terminal setting commands: {error}");
    }
    if let Err(error) = labonair_editor_ui::settings_commands::register_commands(&mut commands) {
        panic!("invalid editor setting commands: {error}");
    }
    if let Err(error) = labonair_settings_ui::command_provider::register_commands(&mut commands) {
        panic!("invalid Settings UI commands: {error}");
    }
    if let Err(error) =
        labonair_command_palette::command_provider::register_commands(&mut commands, palette)
    {
        panic!("invalid command-palette commands: {error}");
    }
    if let Err(error) = labonair_theme_ui::command_provider::register_commands(
        &mut commands,
        &theme,
        crate::theme_loader::themes_dir(),
    ) {
        panic!("invalid theme commands: {error}");
    }
    if let Err(error) =
        labonair_updater_ui::command_provider::register_commands(&mut commands, &updater)
    {
        panic!("invalid updater commands: {error}");
    }
    if let Err(error) =
        labonair_onboarding::command_provider::register_commands(&mut commands, onboarding_open)
    {
        panic!("invalid onboarding commands: {error}");
    }
    if let Err(error) = labonair_workspace::command_provider::register_host_commands(
        &mut commands,
        &workspace,
        open_host_picker,
    ) {
        panic!("invalid Hosts commands: {error}");
    }
    if let Err(error) = labonair_hosts_ui::command_provider::register_management_commands(
        &mut commands,
        host_manager,
    ) {
        panic!("invalid Hosts manager commands: {error}");
    }
    if let Err(error) =
        labonair_transfers_ui::command_provider::register_commands(&mut commands, &transfers)
    {
        panic!("invalid transfer commands: {error}");
    }
    let reload_keymap: labonair_settings_ui::config_commands::ReloadKeymap =
        Rc::new(crate::keymap_loader::reload_and_apply);
    if let Err(error) =
        labonair_settings_ui::config_commands::register_commands(&mut commands, reload_keymap)
    {
        panic!("invalid settings commands: {error}");
    }
    if let Err(error) = labonair_notifications::command_provider::register_commands(&mut commands) {
        panic!("invalid notification commands: {error}");
    }
    let keymap_list = crate::keymap_loader::keymap_list_handler(|cx, user_text| {
        Ok(crate::keymap_loader::keymap_list_rows(cx, user_text))
    });
    if let Err(error) = commands.register(
        labonair_keymap::command_provider::list_descriptor(),
        keymap_list,
    ) {
        panic!("invalid keymap commands: {error}");
    }
    let path_executor = (*cx.background_executor()).clone();
    let path_install_planner: crate::shell_commands::PathInstallPlanner = Rc::new(move || {
        let executor = path_executor.clone();
        executor.spawn(async move {
            labonair_cli::path_install::plan_current().map_err(|error| error.to_string())
        })
    });
    let skill_executor = (*cx.background_executor()).clone();
    let agent_skill_planner: crate::shell_commands::AgentSkillPlanner = Rc::new(move || {
        let executor = skill_executor.clone();
        executor.spawn(async move {
            labonair_cli::agent_skill::plan_user_targets().map_err(|error| error.to_string())
        })
    });
    if let Err(error) = crate::shell_commands::register_commands(
        &mut commands,
        &workspace,
        path_install_planner,
        agent_skill_planner,
    ) {
        panic!("invalid shell commands: {error}");
    }
    cx.set_global(commands);
    cx.set_global(CommandServices {
        resolver: Some(Rc::new(WorkspaceTargets::new(&workspace))),
        host_access: Some(Rc::new(DatabaseHostAccess { database })),
        error_sink: Some(command_error_notification_sink()),
        main_window: Some(main_window),
        confirmation_presenter: Some(Rc::new(|window, prompt, decision, cx| {
            labonair_settings_ui::present_command_confirmation(window, prompt, decision, cx)
        })),
    });
}

pub(crate) fn command_error_notification_sink() -> ErrorSink {
    Rc::new(|descriptor, error, cx| {
        notification_center(cx).update(cx, |center, cx| {
            center.push(
                Notification::error(descriptor.title.clone(), error.to_string()),
                cx,
            );
        });
    })
}

pub(crate) fn register_explorer_commands(
    cx: &mut App,
    explorer: &Entity<labonair_panel_explorer::ExplorerView>,
) {
    cx.update_global::<Commands, _>(|commands, _| {
        if let Err(error) =
            labonair_panel_explorer::command_provider::register_commands(commands, explorer)
        {
            panic!("invalid Explorer commands: {error}");
        }
    });
}

pub(crate) fn register_snippets_commands(
    cx: &mut App,
    snippets: &Entity<labonair_panel_snippets::SnippetsView>,
) {
    cx.update_global::<Commands, _>(|commands, _| {
        if let Err(error) =
            labonair_panel_snippets::command_provider::register_commands(commands, snippets)
        {
            panic!("invalid Snippets commands: {error}");
        }
    });
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use gpui::TestAppContext;

    use super::*;

    #[gpui::test]
    fn shell_host_access_source_fails_closed_on_a_database_error(cx: &mut TestAppContext) {
        let connection = labonair_persistence::initialize_in_memory_database().expect("schema");
        connection
            .execute_batch(
                "INSERT INTO hosts (id, name, host_address, port, username, auth_method, created_at, block_agent_access) VALUES ('open', 'H', 'localhost', 22, 'user', 'none', 0, 0), ('closed', 'H', 'localhost', 22, 'user', 'none', 0, 1)",
            )
            .expect("insert hosts");
        let database = Database(std::sync::Arc::new(std::sync::Mutex::new(connection)));
        let source = DatabaseHostAccess {
            database: database.clone(),
        };

        let answer = Rc::new(RefCell::new(None));
        let slot = answer.clone();
        cx.update(|cx| {
            let task = source.snapshot(cx);
            cx.spawn(async move |_| *slot.borrow_mut() = Some(task.await))
                .detach();
        });
        cx.run_until_parked();
        let access = answer.borrow_mut().take().expect("answered").expect("rows");
        assert!(access.allows("open"));
        assert!(!access.allows("closed"));
        assert!(!access.allows("unknown"));

        database
            .0
            .lock()
            .expect("lock")
            .execute_batch("DROP TABLE hosts")
            .expect("drop hosts");
        let slot = answer.clone();
        cx.update(|cx| {
            let task = source.snapshot(cx);
            cx.spawn(async move |_| *slot.borrow_mut() = Some(task.await))
                .detach();
        });
        cx.run_until_parked();
        assert!(answer.borrow().as_ref().expect("answered").is_err());
    }
}
