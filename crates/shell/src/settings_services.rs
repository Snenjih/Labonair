// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Composition adapters for the small imperative services used by Settings UI.
//!
//! Settings UI owns value rendering and persistence. The composition layer
//! supplies platform discovery services without exposing application state.

use std::sync::Arc;

use gpui::{AnyWindowHandle, Entity};
use labonair_settings::SettingsSurfaceRegistry;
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
        ),
    );
    log_surface_registration(
        "background",
        labonair_background::register_settings_surfaces(
            &mut surfaces,
            open_themes_page,
            |message, cx| {
                labonair_notifications::notification_center(cx).update(cx, |center, cx| {
                    center.push_action_result(
                        labonair_notifications::Notification::error(
                            "Background",
                            "Operation failed",
                        )
                        .details(message),
                        cx,
                    );
                });
            },
        ),
    );
    log_surface_registration(
        "keymap",
        labonair_keymap_ui::register_settings_surfaces(
            &mut surfaces,
            surface_opener(
                "keymap editor",
                shell.clone(),
                main_window,
                |shell, window, cx| {
                    let descriptors = shell.command_registry.descriptors();
                    shell.workspace.update(cx, |workspace, cx| {
                        workspace.open_keymap_tab(descriptors, window, cx);
                    });
                },
            ),
        ),
    );
    log_surface_registration(
        "hosts",
        labonair_hosts_ui::register_settings_surfaces(&mut surfaces, hosts, |cx| {
            labonair_settings_ui::open_settings_window(Some("hosts"), cx)
        }),
    );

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
    .with_about(labonair_updater::CURRENT_VERSION, {
        let shell = shell.clone();
        move |cx| {
            let result = main_window.update(cx, |_, window, cx| {
                shell.update(cx, |shell, cx| {
                    shell.dispatch_command(
                        labonair_command_palette_core::CommandId::CheckForUpdates,
                        labonair_command_palette_core::CommandOrigin::Menu,
                        window,
                        cx,
                    );
                })
            });
            if let Err(error) = result {
                tracing::warn!("could not start the update check from Settings: {error}");
            }
        }
    });
    // The background session host is unix-only (ADR 0009).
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
    shell: Entity<AppShell>,
    main_window: AnyWindowHandle,
    open: impl Fn(&mut AppShell, &mut gpui::Window, &mut gpui::Context<AppShell>) + 'static,
) -> impl Fn(&mut gpui::App) + 'static {
    move |cx| {
        let result = main_window.update(cx, |_, window, cx| {
            shell.update(cx, |shell, cx| {
                open(shell, window, cx);
                window.activate_window();
            })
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
