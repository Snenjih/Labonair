// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Commands owned by the native shell composition surface.

use std::rc::Rc;

use gpui::{App, Entity, Task};
use labonair_commands::{CommandError, CommandRegistryError, Commands};
use labonair_commands_core::{
    Access, CommandDescriptor, CommandIcon, CommandId, ResultSchema, Scope,
};
use labonair_workspace::Workspace;
use serde_json::Value;

type Planner<T> = Rc<dyn Fn() -> Task<Result<T, String>>>;
type Present<T> = Rc<dyn Fn(T, &mut App)>;
type ErrorReporter = Rc<dyn Fn(String, &mut App)>;

pub(crate) type PathInstallPlanner = Planner<labonair_cli::path_install::PathInstallPlan>;
pub(crate) type AgentSkillPlanner = Planner<Vec<labonair_cli::agent_skill::TargetStatus>>;

pub(crate) fn register_commands(
    commands: &mut Commands,
    workspace: &Entity<Workspace>,
    path_install_planner: PathInstallPlanner,
    agent_skill_planner: AgentSkillPlanner,
) -> Result<(), CommandRegistryError> {
    register_full_screen(commands)?;
    register_debug(commands, workspace)?;
    register_path_install(commands, path_install_planner)?;
    register_agent_skill(commands, agent_skill_planner)?;
    register_open_keymap(commands)?;
    Ok(())
}

fn register_full_screen(commands: &mut Commands) -> Result<(), CommandRegistryError> {
    commands.register(
        full_screen_descriptor(),
        Rc::new(|call, cx| {
            let Some(window) = call.window else {
                return Task::ready(Err(CommandError::unavailable("no window available")));
            };
            let result = window
                .update(cx, |_, window, _| window.toggle_fullscreen())
                .map_err(|_| CommandError::unavailable("the window is gone"));
            Task::ready(result.map(|()| Value::Null))
        }),
    )
}

pub(crate) fn full_screen_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(
        CommandId::new("view::ToggleFullScreen"),
        "Toggle Full Screen",
        "View",
    )
    .with_icon(CommandIcon::Square)
    .with_access(Access::Change)
    .with_scope(Scope::Window)
    .with_result(ResultSchema::none())
}

#[cfg(test)]
pub(crate) fn test_command_descriptors() -> Vec<CommandDescriptor> {
    std::iter::once(full_screen_descriptor())
        .chain(
            debug_command_definitions()
                .into_iter()
                .map(|(_, descriptor)| descriptor),
        )
        .collect()
}

fn register_debug(
    commands: &mut Commands,
    workspace: &Entity<Workspace>,
) -> Result<(), CommandRegistryError> {
    for (kind, descriptor) in debug_command_definitions() {
        match kind {
            #[cfg(all(debug_assertions, feature = "gallery"))]
            DebugCommand::OpenComponentGallery => commands.register(
                descriptor,
                Rc::new(|_, cx| {
                    crate::gallery::open_gallery_window(cx);
                    Task::ready(Ok(Value::Null))
                }),
            )?,
            #[cfg(debug_assertions)]
            DebugCommand::CyclePanelDock => {
                let workspace = workspace.clone();
                commands.register(
                    descriptor,
                    Rc::new(move |_, cx| {
                        workspace.update(cx, |workspace, cx| {
                            let position = workspace.docks.primary();
                            let Some(name) = workspace
                                .docks
                                .dock(position)
                                .active_name()
                                .map(str::to_owned)
                            else {
                                return;
                            };
                            if workspace.docks.move_panel(&name, position.next(), cx) {
                                workspace.docks.persist(cx);
                            }
                        });
                        Task::ready(Ok(Value::Null))
                    }),
                )?;
            }
            #[cfg(debug_assertions)]
            DebugCommand::ToggleDockZoom => {
                let workspace = workspace.clone();
                commands.register(
                    descriptor,
                    Rc::new(move |_, cx| {
                        workspace.update(cx, |workspace, cx| {
                            let position = workspace.docks.primary();
                            let zoomed = workspace.docks.dock(position).is_zoomed();
                            workspace.docks.dock_mut(position).set_zoomed(!zoomed);
                            workspace.docks.persist(cx);
                            cx.notify();
                        });
                        Task::ready(Ok(Value::Null))
                    }),
                )?;
            }
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DebugCommand {
    #[cfg(all(debug_assertions, feature = "gallery"))]
    OpenComponentGallery,
    #[cfg(debug_assertions)]
    CyclePanelDock,
    #[cfg(debug_assertions)]
    ToggleDockZoom,
}

fn debug_command_definitions() -> Vec<(DebugCommand, CommandDescriptor)> {
    vec![
        #[cfg(all(debug_assertions, feature = "gallery"))]
        (
            DebugCommand::OpenComponentGallery,
            CommandDescriptor::new(
                CommandId::new("debug::OpenComponentGallery"),
                "Debug: Open Component Gallery",
                "Application",
            )
            .with_icon(CommandIcon::Palette)
            .with_access(Access::Change)
            .with_scope(Scope::App)
            .with_result(ResultSchema::none()),
        ),
        #[cfg(debug_assertions)]
        (
            DebugCommand::CyclePanelDock,
            CommandDescriptor::new(
                CommandId::new("debug::CyclePanelDock"),
                "Debug: Cycle Panel Dock",
                "Application",
            )
            .with_default_binding("cmd-alt-shift-m", None)
            .with_icon(CommandIcon::PanelLeft)
            .with_access(Access::Change)
            .with_scope(Scope::App)
            .with_result(ResultSchema::none()),
        ),
        #[cfg(debug_assertions)]
        (
            DebugCommand::ToggleDockZoom,
            CommandDescriptor::new(
                CommandId::new("debug::ToggleDockZoom"),
                "Debug: Toggle Dock Zoom",
                "Application",
            )
            .with_default_binding("cmd-alt-shift-z", None)
            .with_icon(CommandIcon::Square)
            .with_access(Access::Change)
            .with_scope(Scope::App)
            .with_result(ResultSchema::none()),
        ),
    ]
}

fn register_path_install(
    commands: &mut Commands,
    planner: PathInstallPlanner,
) -> Result<(), CommandRegistryError> {
    register_planned(
        commands,
        labonair_cli::path_install::command_descriptor(),
        planner,
        Rc::new(crate::path_install::request_install),
        Rc::new(crate::path_install::notify_error),
    )
}

fn register_agent_skill(
    commands: &mut Commands,
    planner: AgentSkillPlanner,
) -> Result<(), CommandRegistryError> {
    register_planned(
        commands,
        labonair_cli::agent_skill::command_descriptor(),
        planner,
        Rc::new(crate::agent_skill::request_setup),
        Rc::new(crate::agent_skill::notify_error),
    )
}

fn register_planned<T: 'static>(
    commands: &mut Commands,
    descriptor: CommandDescriptor,
    planner: Planner<T>,
    present: Present<T>,
    report_error: ErrorReporter,
) -> Result<(), CommandRegistryError> {
    commands.register(
        descriptor,
        Rc::new(move |_, cx| {
            let planning = planner();
            let present = present.clone();
            let report_error = report_error.clone();
            cx.spawn(async move |cx| {
                match planning.await {
                    Ok(value) => {
                        let _ = cx.update(|cx| present(value, cx));
                    }
                    Err(error) => {
                        let _ = cx.update(|cx| report_error(error, cx));
                    }
                }
                Ok(Value::Null)
            })
        }),
    )
}

fn register_open_keymap(commands: &mut Commands) -> Result<(), CommandRegistryError> {
    commands.register(
        labonair_keymap::command_provider::open_descriptor(),
        Rc::new(|_, cx| {
            labonair_settings_ui::open_settings_window(Some("keymap"), cx);
            Task::ready(Ok(Value::Null))
        }),
    )
}

#[cfg(test)]
mod tests {
    use std::{
        cell::RefCell,
        rc::Rc,
        time::{Duration, Instant},
    };

    use gpui::{Task, TestAppContext};
    use labonair_cli::path_install::PathInstallPlan;
    use labonair_commands::{Actor, CommandServices, Commands};
    use labonair_commands_core::{CommandErrorCode, CommandId, CommandResult, CommandTarget};

    use super::*;

    fn run(cx: &mut TestAppContext, command: CommandId) -> CommandResult {
        let answer = Rc::new(RefCell::new(None));
        let output = answer.clone();
        cx.update(|cx| {
            let task = labonair_commands::dispatch(
                cx,
                command,
                Value::Null,
                Actor::User,
                CommandTarget::default(),
            );
            cx.spawn(async move |_| *output.borrow_mut() = Some(task.await))
                .detach();
        });
        let started = Instant::now();
        loop {
            cx.run_until_parked();
            if let Some(result) = answer.borrow_mut().take() {
                return result;
            }
            assert!(started.elapsed() < Duration::from_secs(30), "no answer");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn setup(cx: &mut TestAppContext, commands: Commands) {
        cx.update(|cx| {
            labonair_notifications::init(cx);
            cx.set_global(commands);
            cx.set_global(CommandServices::default());
        });
    }

    #[gpui::test]
    fn toggle_full_screen_without_a_window_is_unavailable(cx: &mut TestAppContext) {
        let mut commands = Commands::default();
        register_full_screen(&mut commands).expect("full-screen command registers");
        setup(cx, commands);

        let error =
            run(cx, CommandId::new("view::ToggleFullScreen")).expect_err("window is required");
        assert_eq!(error.code, CommandErrorCode::Unavailable);
    }

    #[gpui::test]
    fn install_in_path_does_not_block_the_foreground(cx: &mut TestAppContext) {
        let (sender, receiver) = futures::channel::oneshot::channel();
        let receiver = Rc::new(RefCell::new(Some(receiver)));
        let executor = cx.update(|cx| (*cx.background_executor()).clone());
        let planner: PathInstallPlanner = Rc::new(move || {
            let receiver = receiver.borrow_mut().take().expect("planner runs once");
            executor.spawn(async move {
                receiver
                    .await
                    .unwrap_or_else(|_| Err("planner cancelled".to_string()))
            })
        });
        let mut commands = Commands::default();
        register_path_install(&mut commands, planner).expect("installer registers");
        setup(cx, commands);

        let answer = Rc::new(RefCell::new(None));
        let output = answer.clone();
        cx.update(|cx| {
            let task = labonair_commands::dispatch(
                cx,
                labonair_cli::path_install::INSTALL_COMMAND,
                Value::Null,
                Actor::User,
                CommandTarget::default(),
            );
            cx.spawn(async move |_| *output.borrow_mut() = Some(task.await))
                .detach();
        });
        cx.run_until_parked();
        assert!(answer.borrow().is_none());

        sender
            .send(Ok(PathInstallPlan {
                executable: "/Applications/Labonair.app/Contents/MacOS/labonair-cli".into(),
                link: "/Users/test/bin/labonair".into(),
            }))
            .expect("planner is waiting");
        cx.run_until_parked();
        assert_eq!(
            answer
                .borrow_mut()
                .take()
                .expect("command completes")
                .unwrap(),
            Value::Null
        );
    }

    #[gpui::test]
    fn install_in_path_shows_the_confirmation_notification(cx: &mut TestAppContext) {
        let plan = PathInstallPlan {
            executable: "/Applications/Labonair.app/Contents/MacOS/labonair-cli".into(),
            link: "/Users/test/bin/labonair".into(),
        };
        let planner: PathInstallPlanner = Rc::new(move || Task::ready(Ok(plan.clone())));
        let mut commands = Commands::default();
        register_path_install(&mut commands, planner).expect("installer registers");
        setup(cx, commands);

        assert_eq!(
            run(cx, labonair_cli::path_install::INSTALL_COMMAND).unwrap(),
            Value::Null
        );
        let notifications = cx.update(|cx| {
            labonair_notifications::notification_center(cx)
                .read(cx)
                .snapshots()
        });
        assert_eq!(notifications.len(), 1);
        assert_eq!(notifications[0].title.as_ref(), "Install Labonair in PATH?");
        assert!(notifications[0]
            .actions
            .iter()
            .any(|action| action.id == "cli.install-path-link"));
    }

    #[test]
    fn debug_commands_exist_only_in_debug_builds() {
        let commands = debug_command_definitions();
        let ids = commands
            .iter()
            .map(|(_, descriptor)| descriptor.id)
            .collect::<Vec<_>>();
        assert_eq!(
            ids.contains(&CommandId::new("debug::CyclePanelDock")),
            cfg!(debug_assertions)
        );
        assert_eq!(
            ids.contains(&CommandId::new("debug::ToggleDockZoom")),
            cfg!(debug_assertions)
        );
        assert_eq!(
            ids.contains(&CommandId::new("debug::OpenComponentGallery")),
            cfg!(all(debug_assertions, feature = "gallery"))
        );
        assert!(commands
            .iter()
            .all(|(_, descriptor)| descriptor.access == Access::Change
                && descriptor.scope == Scope::App));
    }
}
