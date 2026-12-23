// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Shell-side palette event handling, modal mirrors and native window actions.
//!
//! Palette runs dispatch through `Commands`; previews use their separate
//! registry. Minimize and Zoom remain native window actions on the shell root.

use gpui::{App, AppContext as _, Context, DismissEvent, Window};
use labonair_command_palette::{DynamicRows, PaletteData, PaletteEvent};
use labonair_command_palette_core::{CommandSubmenu, PaletteWorkspace};
use labonair_command_palette_core::{SubmenuRegistry, SubmenuSnapshot};
use labonair_commands::{Commands, PreviewHandlerRegistry};
use labonair_commands_core::{CommandError, CommandId};
use labonair_notifications::{notification_center, Notification};
use labonair_settings::{
    EditorSettings, GeneralSettings, Settings as _, TerminalSettings, ThemeSettings,
};

use labonair_workspace::{file_finder::FileFinderView, search_overlay::SearchOverlay};
use serde_json::Value;

use crate::app_shell::AppShell;
use crate::menu;
use crate::modals::{CommandPaletteModal, ForwardEditorModal, ForwardPromptModal, UpdaterModal};

fn register_snapshot(registry: &mut SubmenuRegistry, snapshot: SubmenuSnapshot) {
    if let Err(error) = registry.register(snapshot) {
        tracing::error!(%error, "duplicate built-in submenu id ignored");
    }
}

impl AppShell {
    pub(crate) fn act_minimize(
        &mut self,
        _: &menu::Minimize,
        window: &mut Window,
        _: &mut Context<Self>,
    ) {
        window.minimize_window();
    }

    pub(crate) fn act_zoom_window(
        &mut self,
        _: &menu::ZoomWindow,
        window: &mut Window,
        _: &mut Context<Self>,
    ) {
        window.zoom_window();
    }

    // ── Helper methods the command closures call ──────────────────────────

    /// Toggle the command palette through the modal layer.
    pub(crate) fn toggle_command_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .modal_layer
            .read(cx)
            .active_modal::<CommandPaletteModal>()
            .is_some()
        {
            self.modal_layer.update(cx, |layer, cx| {
                layer.hide_modal(window, cx);
            });
        } else {
            self.show_command_palette(None, window, cx);
        }
    }

    /// Open the command palette as a modal, optionally navigated to `page`.
    pub(crate) fn show_command_palette(
        &mut self,
        page: Option<CommandSubmenu>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Panel-sourced dynamic choices (snippets / AI sessions / branches /
        // hosts / symbols / app themes) are snapshotted at open time; every
        // pref/theme-derived value the palette needs it now reads itself
        // through `PalettePrefs`; there is no per-frame `build_palette_data`.
        let data = self.build_palette_data(cx);
        self.present_command_palette(data, page, window, cx);
    }

    pub(crate) fn show_command_palette_page(
        &mut self,
        page_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), CommandError> {
        let data = self.build_palette_data(cx);
        let page = data.resolve_page(page_id)?;
        self.present_command_palette(data, Some(page), window, cx);
        Ok(())
    }

    fn present_command_palette(
        &mut self,
        data: PaletteData,
        page: Option<CommandSubmenu>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let palette = self.panels.command_palette.clone();
        palette.update(cx, |p, cx| p.set_data(data, cx));
        self.refresh_background_sessions(cx);
        self.modal_layer.update(cx, |layer, cx| {
            layer.open_modal(window, cx, move |window, cx| {
                palette.update(cx, |p, cx| match page {
                    Some(page) => p.open_to_submenu(page, window, cx),
                    None => p.open(window, cx),
                });
                CommandPaletteModal::new(palette.clone(), cx)
            });
        });
    }

    /// Ask the background host for its sessions without blocking the UI, then
    /// republish the palette data. The host list is socket I/O, so it never
    /// runs inside `build_palette_data`.
    fn refresh_background_sessions(&mut self, cx: &mut Context<Self>) {
        let lines = TerminalSettings::try_get(cx)
            .map(|s| s.detached_scrollback_lines())
            .unwrap_or_default();
        let control =
            labonair_terminal::HostControl::new(labonair_filesystem::paths::data_dir(), lines);
        cx.spawn(async move |this, cx| {
            let sessions = control.list().await.unwrap_or_default();
            this.update(cx, |this, cx| {
                if sessions == this.background_sessions {
                    return;
                }
                this.background_sessions = sessions;
                let data = this.build_palette_data(cx);
                this.panels.command_palette.update(cx, |p, cx| {
                    p.set_data(data, cx);
                    cx.notify();
                });
            })
            .ok();
        })
        .detach();
    }

    /// `Cmd+F` — toggle the workspace's transient search overlay.
    pub(crate) fn toggle_search_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let workspace = self.workspace.clone();
        let theme = self.theme.clone();
        self.modal_layer.update(cx, |layer, cx| {
            layer.toggle_modal::<SearchOverlay, _>(window, cx, move |window, cx| {
                SearchOverlay::new(workspace, theme, window, cx)
            });
        });
    }

    /// `Cmd+Shift+O` — open the Editor-owned fuzzy file finder in the single
    /// existing modal overlay layer.
    pub(crate) fn toggle_file_finder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let workspace = self.workspace.clone();
        let theme = self.theme.clone();
        self.modal_layer.update(cx, |layer, cx| {
            layer.toggle_modal::<FileFinderView, _>(window, cx, move |window, cx| {
                FileFinderView::new(workspace, theme, window, cx)
            });
        });
    }

    /// Present the port-forward editor; its submit is performed by the workspace.
    pub(crate) fn open_forward_editor(
        &mut self,
        host_id: Option<String>,
        quick: Option<labonair_forwards::QuickSpec>,
        edit: Option<labonair_forwards::SavedForward>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let workspace = self.workspace.clone();
        let theme = self.theme.clone();
        let forwards = workspace.read(cx).port_forwards();
        let hosts = forwards.read(cx).editor_hosts(cx);
        let saved = forwards.read(cx).saved_by_host(cx);
        let defaults = forwards.read(cx).editor_defaults(cx);
        self.modal_layer.update(cx, |layer, cx| {
            layer.open_modal(window, cx, move |window, cx| {
                let editor = cx.new(|cx| {
                    labonair_forwards_ui::ForwardEditor::new(
                        theme,
                        labonair_forwards_ui::EditorInit {
                            hosts,
                            host_id,
                            quick: quick.as_ref(),
                            edit: edit.as_ref(),
                            defaults,
                        },
                        window,
                        cx,
                    )
                    .with_saved_forwards(saved)
                });
                cx.subscribe(
                    &editor,
                    move |_, _, event: &labonair_forwards::ForwardEditorEvent, cx| {
                        if let labonair_forwards::ForwardEditorEvent::Submit { .. } = event {
                            forwards.update(cx, |f, cx| f.submit_editor(event.clone(), cx));
                        }
                        cx.emit(DismissEvent);
                    },
                )
                .detach();
                ForwardEditorModal::new(editor, cx)
            });
        });
    }

    /// Present the prompt dialog of an `AwaitingInput` forward; at most one
    /// prompt dialog is open at a time.
    pub(crate) fn open_forward_prompt(
        &mut self,
        forward_id: labonair_ssh::ForwardId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .modal_layer
            .read(cx)
            .active_modal::<ForwardPromptModal>()
            .is_some()
        {
            return;
        }
        let workspace = self.workspace.clone();
        let theme = self.theme.clone();
        let forwards = workspace.read(cx).port_forwards();
        let pending = forwards
            .read(cx)
            .snapshot()
            .iter()
            .find_map(|f| match &f.state {
                labonair_ssh::ForwardState::AwaitingInput(p) if f.spec.id == forward_id => {
                    Some(p.clone())
                }
                _ => None,
            });
        let Some(pending) = pending else {
            return;
        };
        self.modal_layer.update(cx, |layer, cx| {
            layer.open_modal(window, cx, move |window, cx| {
                let id = forward_id.clone();
                let dialog = cx.new(|cx| {
                    labonair_forwards_ui::ForwardPromptDialog::new(theme, id, pending, window, cx)
                });
                cx.subscribe(
                    &dialog,
                    move |_, _, event: &labonair_forwards_ui::ForwardPromptEvent, cx| {
                        if let labonair_forwards_ui::ForwardPromptEvent::Answer {
                            forward_id,
                            request_id,
                            answer,
                        } = event
                        {
                            forwards.update(cx, |f, _| {
                                f.answer_prompt(
                                    forward_id.clone(),
                                    request_id.clone(),
                                    answer.clone(),
                                )
                            });
                        }
                        cx.emit(DismissEvent);
                    },
                )
                .detach();
                ForwardPromptModal { inner: dialog }
            });
        });
    }

    /// Close the prompt dialog when its prompt is no longer pending (answered
    /// elsewhere, forward closed or failed).
    pub(crate) fn sync_forward_prompt_modal(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(modal) = self
            .modal_layer
            .read(cx)
            .active_modal::<ForwardPromptModal>()
        else {
            return;
        };
        let (id, request_id) = {
            let dialog = modal.read(cx).inner.read(cx);
            (dialog.forward_id().clone(), dialog.request_id().clone())
        };
        let forwards = self.workspace.read(cx).port_forwards();
        let pending = forwards.read(cx).snapshot().iter().any(|f| {
            f.spec.id == id
                && matches!(&f.state, labonair_ssh::ForwardState::AwaitingInput(p) if p.request_id == request_id)
        });
        if !pending {
            self.modal_layer.update(cx, |layer, cx| {
                layer.hide_modal(window, cx);
            });
        }
    }

    // ── Modal-layer mirrors (driven from `render`) ────────────────────────

    /// Mirror the updater dialog's visibility into the modal layer. Driven from
    /// `render` since `dialog_open` is flipped by the async update check.
    pub(crate) fn sync_updater_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let want = self.panels.updater.read(cx).dialog_visible();
        let have = self
            .modal_layer
            .read(cx)
            .active_modal::<UpdaterModal>()
            .is_some();
        if want == have {
            return;
        }
        let updater = self.panels.updater.clone();
        self.modal_layer.update(cx, |layer, cx| {
            if want {
                layer.open_modal(window, cx, move |_, cx| UpdaterModal::new(updater, cx));
            } else {
                layer.hide_modal(window, cx);
            }
        });
    }

    // ── Palette event handler ────────────────────────────────────────────

    /// Compose immutable dynamic submenu snapshots from the owning
    /// capabilities. The palette receives this registry and only renders or
    /// forwards its typed actions; it does not read feature entities.
    fn build_palette_data(&self, cx: &App) -> PaletteData {
        let mut submenus = SubmenuRegistry::default();

        register_snapshot(
            &mut submenus,
            labonair_theme::command_provider::color_mode_submenu(
                GeneralSettings::try_get(cx)
                    .map(|settings| match settings.theme_pref() {
                        labonair_settings::content::general::ThemePref::Light => {
                            labonair_theme::ThemePreference::Light
                        }
                        labonair_settings::content::general::ThemePref::Dark => {
                            labonair_theme::ThemePreference::Dark
                        }
                        labonair_settings::content::general::ThemePref::System => {
                            labonair_theme::ThemePreference::System
                        }
                    })
                    .unwrap_or(labonair_theme::ThemePreference::System),
            ),
        );

        let tabs = labonair_workspace::command_provider::tabs_submenu(
            self.workspace
                .read(cx)
                .palette_tab_rows(cx)
                .into_iter()
                .map(|tab| (tab.id, tab.label, tab.kind_title)),
        );
        register_snapshot(&mut submenus, tabs);

        let space_rows = self.workspace.read(cx).space_rows(cx);
        register_snapshot(
            &mut submenus,
            labonair_workspace::command_provider::spaces_switch_submenu(&space_rows),
        );
        register_snapshot(
            &mut submenus,
            labonair_workspace::command_provider::spaces_join_submenu(&space_rows),
        );

        let hosts = labonair_hosts::command_provider::host_submenu(
            "hosts",
            "Hosts",
            CommandSubmenu::Hosts,
            false,
            self.workspace.read(cx).host_picker_rows(cx),
        );
        register_snapshot(&mut submenus, hosts);

        let sftp_hosts = labonair_hosts::command_provider::host_submenu(
            "sftp-hosts",
            "SFTP Hosts",
            CommandSubmenu::SftpHosts,
            true,
            self.workspace.read(cx).host_picker_rows(cx),
        );
        register_snapshot(&mut submenus, sftp_hosts);

        let recent_hosts = labonair_hosts::command_provider::host_submenu(
            "recent-hosts",
            "Recent Hosts",
            CommandSubmenu::RecentHosts,
            false,
            self.workspace.read(cx).recent_host_picker_rows(cx, 5),
        );
        register_snapshot(&mut submenus, recent_hosts);

        let host_choices: Vec<labonair_forwards::HostChoice> = self
            .workspace
            .read(cx)
            .host_picker_rows(cx)
            .into_iter()
            .map(|row| labonair_forwards::HostChoice {
                id: row.id,
                name: row.name,
                subtitle: row.subtitle,
            })
            .collect();
        let forward_rows = self
            .workspace
            .read(cx)
            .port_forwards()
            .read(cx)
            .palette_rows(cx);
        register_snapshot(
            &mut submenus,
            labonair_forwards::forwards_hosts_submenu(&host_choices),
        );
        register_snapshot(
            &mut submenus,
            labonair_forwards::route_hosts_submenu(&host_choices),
        );
        register_snapshot(
            &mut submenus,
            labonair_forwards::via_targets_submenu(&host_choices),
        );
        register_snapshot(
            &mut submenus,
            labonair_forwards::saved_forwards_submenu(&forward_rows),
        );
        register_snapshot(
            &mut submenus,
            labonair_forwards::active_forwards_submenu(&forward_rows),
        );
        // Descriptor-only pages: their rows come from the dynamic-row hook.
        register_snapshot(&mut submenus, labonair_forwards::forwards_quick_submenu());
        register_snapshot(&mut submenus, labonair_forwards::via_jumps_submenu());

        let app_theme = ThemeSettings::try_get(cx)
            .map(|s| {
                if labonair_theme::theme_store(cx).read(cx).mode()
                    == labonair_theme::ThemeMode::Dark
                {
                    s.dark_theme().to_string()
                } else {
                    s.light_theme().to_string()
                }
            })
            .unwrap_or_else(|| "default".to_string());
        let active_theme_id = if app_theme.is_empty() {
            "default"
        } else {
            app_theme.as_str()
        };
        let active_editor_theme = EditorSettings::try_get(cx)
            .and_then(|settings| labonair_theme::EditorThemeId::from_slug(settings.editor_theme()))
            .unwrap_or_default();

        let snippets = labonair_snippets::command_provider::snippets_submenu(
            self.panels.snippets.read(cx).snippet_choices(),
        );
        register_snapshot(&mut submenus, snippets);

        register_snapshot(
            &mut submenus,
            labonair_terminal::command_provider::terminals_submenu(
                self.workspace
                    .read(cx)
                    .background_terminal_rows(&self.background_sessions, cx),
            ),
        );

        let git_branches = labonair_git::command_provider::branches_submenu(
            self.panels.git_panel.read(cx).branch_choices(),
        );
        register_snapshot(&mut submenus, git_branches);

        let symbols = labonair_editor::command_provider::outline_submenu(
            self.workspace.read(cx).editor_symbol_picker_rows(cx),
        );
        register_snapshot(&mut submenus, symbols);

        let diagnostics = labonair_editor::command_provider::diagnostics_submenu(
            self.workspace.read(cx).editor_diagnostic_picker_rows(cx),
        );
        register_snapshot(&mut submenus, diagnostics);

        let app_themes = labonair_theme::command_provider::app_themes_submenu(
            labonair_theme::command_provider::app_theme_choices()
                .into_iter()
                .map(|(id, name)| (id.clone(), name, id == active_theme_id)),
        );
        register_snapshot(&mut submenus, app_themes);

        let active_icon_theme_id = ThemeSettings::try_get(cx)
            .map(|s| s.icon_theme().to_string())
            .unwrap_or_else(|| "default".to_string());
        let active_icon_theme_id = if active_icon_theme_id.is_empty() {
            "default"
        } else {
            active_icon_theme_id.as_str()
        };
        let icon_themes = labonair_theme::command_provider::icon_themes_submenu(
            labonair_theme::command_provider::icon_theme_choices()
                .into_iter()
                .map(|(id, name)| {
                    (
                        id.clone(),
                        name,
                        Some("built-in".to_string()),
                        id == active_icon_theme_id,
                    )
                }),
        );
        register_snapshot(&mut submenus, icon_themes);

        let status_bar_hidden = labonair_workspace::command_provider::hidden_status_items_submenu(
            self.workspace.read(cx).hidden_status_bar_items(),
        );
        register_snapshot(&mut submenus, status_bar_hidden);

        register_snapshot(
            &mut submenus,
            labonair_settings_ui::command_provider::choice_submenu(
                CommandSubmenu::UiDensity,
                "uiDensity",
                "UI Density",
                ThemeSettings::try_get(cx)
                    .map(|s| s.ui_density().to_string())
                    .as_deref()
                    .unwrap_or("default"),
            ),
        );
        register_snapshot(
            &mut submenus,
            labonair_settings_ui::command_provider::choice_submenu(
                CommandSubmenu::TerminalCursorStyle,
                "terminalCursorStyle",
                "Cursor Style",
                match TerminalSettings::try_get(cx).map(|s| s.cursor_style()) {
                    Some(labonair_settings::content::terminal::CursorStyle::Block) => "block",
                    Some(labonair_settings::content::terminal::CursorStyle::Underline) => {
                        "underline"
                    }
                    _ => "bar",
                },
            ),
        );
        register_snapshot(
            &mut submenus,
            labonair_editor::command_provider::language_submenu(
                self.workspace.read(cx).active_editor_language_picker(cx),
            ),
        );

        let editor_themes = labonair_theme::command_provider::editor_themes_submenu(
            labonair_theme::EditorThemeId::ALL
                .into_iter()
                .map(|id| (id, active_editor_theme == id)),
        );
        register_snapshot(&mut submenus, editor_themes);

        crate::palette_data::build_palette_data(
            cx.global::<Commands>().descriptors().to_vec(),
            submenus,
            Some(DynamicRows(std::rc::Rc::new(
                move |submenu, carry, query| {
                    labonair_forwards::dynamic_rows(submenu, carry, query, &host_choices)
                },
            ))),
        )
    }

    /// Dispatch palette commands and route live previews to their owner.
    pub(crate) fn handle_palette_event(&mut self, event: PaletteEvent, cx: &mut Context<Self>) {
        match event {
            PaletteEvent::Run { id, args, target } => dispatch_palette_run(id, args, target, cx),
            PaletteEvent::Preview(request) | PaletteEvent::PreviewReset(request) => {
                let preview_handlers = cx.try_global::<PreviewHandlerRegistry>().cloned();
                if !preview_handlers.is_some_and(|registry| registry.dispatch(&request, cx)) {
                    tracing::warn!(?request, "unhandled command-palette preview request");
                }
            }
            PaletteEvent::HistoryCleared(result) => {
                notification_center(cx).update(cx, |center, cx| match result {
                    Ok(()) => center.push(
                        Notification::success(
                            "Command Palette History",
                            "Local command history was cleared.",
                        ),
                        cx,
                    ),
                    Err(error) => center.push(
                        Notification::problem(
                            &crate::problems::CLEAR_COMMAND_PALETTE_HISTORY,
                            format!("Could not clear local history: {error}"),
                        ),
                        cx,
                    ),
                });
            }
        }
    }
}

fn dispatch_palette_run(
    id: CommandId,
    args: Value,
    target: labonair_commands_core::CommandTarget,
    cx: &mut App,
) {
    labonair_commands::dispatch_user_to(cx, id, args, target);
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use gpui::{Task, TestAppContext};
    use labonair_command_palette_core::SubmenuAction;
    use labonair_commands::{CommandServices, Commands};
    use labonair_commands_core::{
        Access, ArgKind, ArgSpec, CommandDescriptor, CommandId, CommandTarget, Scope,
    };

    use super::*;

    mod palette_fixture {
        include!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/common/palette_fixture.rs"
        ));
    }
    use palette_fixture::{static_row_command_descriptors, static_submenus};

    fn assert_action_registered(
        action: &SubmenuAction,
        ids: &std::collections::HashSet<CommandId>,
        page: &str,
    ) {
        if let SubmenuAction::Run { id, .. } = action {
            assert!(
                ids.contains(id),
                "{page} has an unregistered row command {id}"
            );
        }
    }

    #[gpui::test]
    fn a_palette_row_with_invalid_arguments_reports_bad_args_in_a_notification(
        cx: &mut TestAppContext,
    ) {
        let notifications = cx.update(labonair_notifications::init);
        let id = CommandId::new("test::PaletteArguments");
        let mut commands = Commands::default();
        commands
            .register(
                CommandDescriptor::new(id, "Palette Arguments", "Test")
                    .with_arg(ArgSpec::required("value", ArgKind::String, "Value"))
                    .with_access(Access::Change)
                    .with_scope(Scope::App),
                Rc::new(|_, _| Task::ready(Ok(Value::Null))),
            )
            .expect("command registers");
        cx.update(|cx| {
            cx.set_global(commands);
            cx.set_global(CommandServices {
                error_sink: Some(crate::command_services::command_error_notification_sink()),
                ..Default::default()
            });
            let event = PaletteEvent::Run {
                id,
                args: Value::Null,
                target: CommandTarget::default(),
            };
            match event {
                PaletteEvent::Run { id, args, target } => {
                    dispatch_palette_run(id, args, target, cx)
                }
                _ => panic!("expected a palette run event"),
            }
        });
        cx.run_until_parked();

        let errors = cx.update(|cx| notifications.read(cx).snapshots());
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].severity, labonair_notifications::Severity::Error);
        assert!(errors[0].body.contains("bad_args"));
    }

    #[test]
    fn every_static_submenu_row_carries_a_registered_command() {
        let registered: std::collections::HashSet<_> = static_row_command_descriptors()
            .into_iter()
            .map(|descriptor| descriptor.id)
            .collect();
        let submenus = static_submenus();

        for snapshot in submenus.iter() {
            for item in &snapshot.items {
                assert_action_registered(&item.action, &registered, &snapshot.descriptor.id);
                if let Some(secondary) = &item.secondary {
                    assert_action_registered(
                        &secondary.action,
                        &registered,
                        &snapshot.descriptor.id,
                    );
                }
            }
        }
    }
}
