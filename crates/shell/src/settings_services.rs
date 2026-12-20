// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Composition adapters for the small imperative services used by Settings UI.
//!
//! Settings UI owns value rendering and persistence. The composition layer
//! supplies platform discovery services without exposing application state.

use std::{rc::Rc, sync::Arc};

use gpui::{AnyWindowHandle, Entity};
use labonair_commands_core::CommandId;
use labonair_settings::{
    SettingsSurface, SettingsSurfaceContribution, SettingsSurfaceId, SettingsSurfacePage,
    SettingsSurfaceRegistry,
};
use labonair_settings_ui::{
    ServiceFuture, SettingsFileTarget, SettingsServices, SystemFontService,
};

use crate::app_shell::AppShell;

/// Lists the families of the shared [`labonair_theme::FontCatalog`] — the same
/// source the typography resolver checks against, so the picker only offers
/// families that will actually resolve.
struct ThemeSystemFontService(Option<std::sync::Arc<labonair_theme::FontCatalog>>);

impl SystemFontService for ThemeSystemFontService {
    fn list(&self) -> ServiceFuture<Vec<String>> {
        let families = self.0.as_ref().map(|catalog| catalog.families());
        Box::pin(async move { families.ok_or_else(|| "font catalog not initialised".to_string()) })
    }
}

pub(crate) fn settings_services(
    shell: Entity<AppShell>,
    main_window: AnyWindowHandle,
    hosts: Entity<labonair_hosts_ui::HostManagerView>,
    cx: &gpui::App,
) -> SettingsServices {
    let mut surfaces = SettingsSurfaceRegistry::default();
    // The owner surfaces of the Themes page render inline in the Settings
    // window; their fallback entry point simply opens that page.
    let open_themes_page =
        |cx: &mut gpui::App| labonair_settings_ui::open_settings_window(Some("themes"), cx);
    log_surface_registration(
        "theme",
        labonair_theme_ui::register_settings_surfaces(
            &mut surfaces,
            open_themes_page,
            crate::theme_loader::themes_dir(),
            {
                let shell = shell.clone();
                move |path: std::path::PathBuf, cx: &mut gpui::App| {
                    let result = main_window.update(cx, |_, window, cx| {
                        shell.update(cx, |shell, cx| {
                            shell.workspace.update(cx, |workspace, cx| {
                                workspace.open_file(
                                    path.to_string_lossy().into_owned(),
                                    false,
                                    window,
                                    cx,
                                );
                            });
                            window.activate_window();
                        })
                    });
                    if let Err(error) = result {
                        tracing::warn!("could not open the theme file in the editor: {error}");
                    }
                }
            },
        ),
    );
    log_surface_registration(
        "background",
        labonair_background::register_settings_surfaces(
            &mut surfaces,
            open_themes_page,
            |message, cx| {
                labonair_notifications::notification_center(cx).update(cx, |center, cx| {
                    center.push(
                        labonair_notifications::Notification::problem(
                            &crate::problems::BACKGROUND,
                            "Operation failed",
                        )
                        .details(message),
                        cx,
                    );
                });
            },
        ),
    );
    let raw_shell = shell.clone();
    let raw_window = main_window;
    let open_raw: labonair_keymap_ui::OpenRawCallback = Rc::new(move |_, cx| {
        if let Err(error) = raw_window.update(cx, |_, window, cx| {
            raw_shell.update(cx, |shell, cx| {
                shell.workspace.update(cx, |workspace, cx| {
                    workspace.open_or_create_user_keymap_json(window, cx);
                });
            });
            window.activate_window();
        }) {
            tracing::warn!("could not open keymap.json in the main workspace: {error}");
        }
    });
    log_surface_registration(
        "keymap",
        labonair_keymap_ui::register_settings_surfaces(&mut surfaces, open_raw, |cx| {
            labonair_settings_ui::open_settings_window(Some("keymap"), cx)
        }),
    );
    log_surface_registration(
        "hosts",
        labonair_hosts_ui::register_settings_surfaces(&mut surfaces, hosts, |cx| {
            labonair_settings_ui::open_settings_window(Some("hosts"), cx)
        }),
    );

    for (id, title, description, command) in [
        (
            "cli-path",
            "Command line tool",
            "Link the labonair command into your PATH.",
            labonair_cli::path_install::INSTALL_COMMAND,
        ),
        (
            "cli-agent-skill",
            "Agent skill",
            "Set up the Labonair skill for coding agents.",
            labonair_cli::agent_skill::INSTALL_COMMAND,
        ),
    ] {
        // The command asks for confirmation in the main window.
        let open = surface_opener(title, main_window, command);
        log_surface_registration(
            "command line",
            surfaces.register(SettingsSurfaceContribution::new(
                SettingsSurface::new(
                    SettingsSurfaceId::new(id),
                    title,
                    description,
                    "Install\u{2026}",
                    SettingsSurfacePage::section(
                        "sessions-host",
                        "Sessions & Host",
                        "Control & command line",
                    ),
                ),
                open,
            )),
        );
    }

    let file_shell = shell.clone();
    let file_window = main_window;
    let services = SettingsServices::new(
        Arc::new(ThemeSystemFontService(labonair_theme::font_catalog(cx))),
        move |target, _settings_window, cx| {
            let result = file_window.update(cx, |_, main_window, cx| {
                file_shell.update(cx, |shell, cx| {
                    let opened = shell.workspace.update(cx, |workspace, cx| match target {
                        SettingsFileTarget::User => {
                            workspace.open_or_create_user_settings_json(main_window, cx);
                            true
                        }
                        SettingsFileTarget::Project => {
                            workspace.open_or_create_project_settings(main_window, cx)
                        }
                        SettingsFileTarget::Script => {
                            let config_dir = labonair_filesystem::paths::config_dir();
                            let entry = std::env::var_os("LABONAIR_INIT")
                                .map(std::path::PathBuf::from)
                                .unwrap_or_else(|| config_dir.join("init.lua"));
                            workspace.open_file(
                                entry.to_string_lossy().into_owned(),
                                false,
                                main_window,
                                cx,
                            );
                            true
                        }
                    });
                    if opened {
                        main_window.activate_window();
                    }
                })
            });
            if let Err(error) = result {
                tracing::warn!("could not open Settings JSON in the main workspace: {error}");
            }
        },
        surfaces,
    )
    .with_tab_preview(labonair_workspace::tab_preview)
    .with_about(labonair_updater::CURRENT_VERSION, {
        move |cx| {
            let result = main_window.update(cx, |_, window, cx| {
                window.activate_window();
                labonair_commands::dispatch_user(
                    cx,
                    CommandId::new("app::CheckForUpdates"),
                    serde_json::Value::Null,
                );
            });
            if let Err(error) = result {
                tracing::warn!("could not start the update check from Settings: {error}");
            }
        }
    });
    // The background session host is unix-only (ADR 0006).
    #[cfg(unix)]
    let services = {
        use labonair_settings::{Settings as _, TerminalSettings};
        let lines = TerminalSettings::try_get(cx).map_or(5_000, |s| s.detached_scrollback_lines());
        services.with_background_host(Arc::new(
            crate::background_host_service::DaemonHostService::new(lines),
        ))
    };
    #[cfg(not(unix))]
    let _ = cx;
    services
}

fn surface_opener(
    owner_action: &'static str,
    main_window: AnyWindowHandle,
    command: CommandId,
) -> impl Fn(&mut gpui::App) + 'static {
    move |cx| {
        let result = main_window.update(cx, |_, window, cx| {
            window.activate_window();
            labonair_commands::dispatch_user(cx, command, serde_json::Value::Null);
        });
        if let Err(error) = result {
            tracing::warn!("could not open Settings owner action `{owner_action}`: {error}");
        }
    }
}

fn log_surface_registration(owner: &'static str, result: Result<(), String>) {
    if let Err(error) = result {
        tracing::error!("could not register {owner} Settings surfaces: {error}");
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, rc::Rc};

    use gpui::{AnyWindowHandle, TestAppContext, VisualTestContext};
    use labonair_commands::{CommandServices, Commands};
    use labonair_commands_core::{Access, Actor, CommandDescriptor, Scope};
    use serde_json::Value;

    use super::*;

    fn register_test_command(
        cx: &mut TestAppContext,
        id: CommandId,
        called: Rc<Cell<bool>>,
        actor: Rc<Cell<Option<Actor>>>,
        source_window: Rc<Cell<Option<u64>>>,
    ) {
        let mut commands = Commands::default();
        commands
            .register(
                CommandDescriptor::new(id, "Settings action", "Test")
                    .with_access(Access::Change)
                    .with_scope(Scope::Window),
                Rc::new(move |call, _| {
                    called.set(true);
                    actor.set(Some(call.actor));
                    source_window.set(call.window.map(|window| window.window_id().as_u64()));
                    gpui::Task::ready(Ok(Value::Null))
                }),
            )
            .expect("settings command registers");
        cx.update(|cx| {
            cx.set_global(commands);
            cx.set_global(CommandServices::default());
        });
    }

    fn main_window(cx: &mut TestAppContext) -> AnyWindowHandle {
        cx.add_empty_window()
            .update(|window, _| window.window_handle())
    }

    #[gpui::test]
    fn settings_window_actions_dispatch_as_a_user(cx: &mut TestAppContext) {
        let main_window = main_window(cx);
        let called = Rc::new(Cell::new(false));
        let actor = Rc::new(Cell::new(None));
        let source_window = Rc::new(Cell::new(None));
        let command = CommandId::new("settings::TestAction");
        register_test_command(cx, command, called.clone(), actor.clone(), source_window);

        cx.update(|cx| surface_opener("test settings action", main_window, command)(cx));
        cx.run_until_parked();

        assert!(called.get());
        assert_eq!(actor.get(), Some(Actor::User));
    }

    #[gpui::test]
    fn settings_window_closed_does_not_break_the_main_window_dispatch(cx: &mut TestAppContext) {
        let main_window = main_window(cx);
        let settings_window = cx
            .add_empty_window()
            .update(|window, _| window.window_handle());
        let mut settings_context = VisualTestContext::from_window(settings_window, cx);
        settings_context.update(|window, cx| {
            window.on_window_should_close(cx, |_, _| true);
        });
        assert!(settings_context.simulate_close());

        let called = Rc::new(Cell::new(false));
        let actor = Rc::new(Cell::new(None));
        let source_window = Rc::new(Cell::new(None));
        let command = CommandId::new("settings::AfterClose");
        register_test_command(
            cx,
            command,
            called.clone(),
            actor.clone(),
            source_window.clone(),
        );

        cx.update(|cx| surface_opener("test settings action", main_window, command)(cx));
        cx.run_until_parked();

        assert!(called.get());
        assert_eq!(actor.get(), Some(Actor::User));
        assert_eq!(source_window.get(), Some(main_window.window_id().as_u64()));
    }
}
