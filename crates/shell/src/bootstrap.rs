// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Startup wiring for [`AppShell`] — extracted from `AppShell::new` in T17-006.
//!
//! [`bootstrap`] builds every child entity (workspace, panels, palette,
//! updater, docks, status bar, modal layer, titlebar), runs the
//! ordered startup sequence (MCP-prefs hydrate → session snapshot → theme
//! preference → `apply_prefs_to_theme` → keybinds → settings deps → updater
//! check) and sets up the reactive edges that used to be a dozen
//! `cx.observe(&x, |_,_,cx| cx.notify())` lines plus the per-frame
//! `drain_pending_*` / `sync_live_bridge` calls.
//!
//! Ordering is load-bearing (see the task `## Warnungen`): MCP port before MCP
//! enable, theme preference before the first render, session snapshot before
//! the default tabs.

use std::{rc::Rc, sync::Arc};

use gpui::{App, AppContext, Context, Entity, PathPromptOptions, Window, WindowBounds};
use labonair_hosts_ui::{ForwardAction, HostManagerEvent, HostManagerView};
use labonair_mcp_core::{
    preferences::McpPreferences, McpEventSource, McpSessionAccessService, McpTabOperationService,
};
use labonair_mcp_server::contract::{McpEventSourceAdapter, McpSessionAccessAdapter};
use labonair_mcp_server::{
    mcp_set_auto_revoke_minutes, mcp_set_enabled, mcp_set_max_command_timeout_secs, mcp_set_port,
};
use labonair_notifications::{notification_center, Notification, NotificationCenter};
use labonair_sftp::{SftpBrowserService, SftpSessionService};
use labonair_ssh::{
    SshConfigService, SshConnectionService, SshConnectionTester, SshEventSource, SshForwardService,
    SshPtyService, SshRemoteCommandService, SshRemoteFileService,
};
use labonair_terminal::TerminalRegistry;
use labonair_transfers::{TransferEventSource, TransferService};
use labonair_transfers_ui::{TransferUiEvent, TransfersView};
use tokio::runtime::Handle as TokioHandle;

use labonair_command_palette::{CommandPalette, CommandSubmenu, PaletteEvent};
use labonair_panel_explorer::{ExplorerEvent, ExplorerView};
use labonair_panel_git_graph::GitGraphView;
use labonair_panel_scm::{GitPanelView, ScmEvent};
use labonair_panel_snippets::SnippetsView;
use labonair_settings::{
    flush_user_settings_writes, GeneralSettings, Settings as _, WorkspaceSettings,
};
use labonair_settings_ui::set_settings_deps;
use labonair_workspace::agent_access::AgentAccessStore;
use labonair_workspace::live_bridge::{LiveSnapshot, WorkspaceLiveBridge};
use labonair_workspace::modal_layer::ModalLayer;
use labonair_workspace::status_bar::StatusBar;

use crate::app_shell::{AppShell, ShellPanels};
use crate::composition::AppComposition;
use crate::local_terminal_access::TerminalRegistryAccess;
use crate::settings_services::settings_services;
use crate::status_items::register_builtin_status_items;
use crate::theme::ThemeStore;
use crate::titlebar::{Titlebar, TitlebarEvent};
use crate::updater::UpdaterView;
use crate::window_state;
use crate::workspace::{Workspace, WorkspaceEvent};
use labonair_background::BackgroundStore;

/// How often the AI live-bridge command queue is drained on the main thread.
/// The queue is only ever fed by AI agent tool calls (seconds apart), so this
/// replaces the former per-frame drain with a light background poll — the same
/// idiom `Workspace` uses for its SSH / transfer event bridges.
const LIVE_DRAIN_INTERVAL: std::time::Duration = std::time::Duration::from_millis(120);

/// Ask the platform for one project directory and apply the result through
/// the workspace's explicit identity boundary. The shell owns the platform
/// picker, but it does not own project state.
fn open_project_picker(workspace: Entity<Workspace>, cx: &mut Context<AppShell>) {
    let receiver = cx.prompt_for_paths(PathPromptOptions {
        files: false,
        directories: true,
        multiple: false,
        prompt: Some("Open Project".into()),
    });

    cx.spawn(async move |_this, cx| {
        let result = receiver.await;
        match result {
            Ok(Ok(Some(paths))) => {
                let Some(root) = paths.into_iter().find(|path| path.is_dir()) else {
                    let _ = cx.update(|app| {
                        notification_center(app).update(app, |center, cx| {
                            center.push(
                                Notification::error(
                                    "Open Project",
                                    "The selected path is not an accessible folder.",
                                ),
                                cx,
                            );
                        });
                    });
                    return;
                };
                let _ = workspace.update(cx, |workspace, cx| {
                    workspace.open_project_in_place(root, cx);
                });
            }
            Ok(Err(error)) => {
                let message = format!("The project folder picker could not be opened: {error}");
                let _ = cx.update(|app| {
                    notification_center(app).update(app, |center, cx| {
                        center.push(Notification::error("Open Project", message), cx);
                    });
                });
            }
            Ok(Ok(None)) | Err(_) => {}
        }
    })
    .detach();
}

/// Same platform picker as [`open_project_picker`], but the resolved folder
/// creates and switches to a *new* Space (T20-008) instead of re-rooting the
/// current one — the Workspace/shell boundary is identical, just a different
/// `Workspace` entry point on success.
fn new_project_space_picker(workspace: Entity<Workspace>, cx: &mut Context<AppShell>) {
    let receiver = cx.prompt_for_paths(PathPromptOptions {
        files: false,
        directories: true,
        multiple: false,
        prompt: Some("New Space from Folder".into()),
    });

    cx.spawn(async move |_this, cx| {
        let result = receiver.await;
        match result {
            Ok(Ok(Some(paths))) => {
                let Some(root) = paths.into_iter().find(|path| path.is_dir()) else {
                    let _ = cx.update(|app| {
                        notification_center(app).update(app, |center, cx| {
                            center.push(
                                Notification::error(
                                    "New Space",
                                    "The selected path is not an accessible folder.",
                                ),
                                cx,
                            );
                        });
                    });
                    return;
                };
                let _ = workspace.update(cx, |workspace, cx| {
                    workspace.create_space_from_project(root, cx);
                });
            }
            Ok(Err(error)) => {
                let message = format!("The project folder picker could not be opened: {error}");
                let _ = cx.update(|app| {
                    notification_center(app).update(app, |center, cx| {
                        center.push(Notification::error("New Space", message), cx);
                    });
                });
            }
            Ok(Ok(None)) | Err(_) => {}
        }
    })
    .detach();
}

/// Rebuild the AI live-bridge [`LiveSnapshot`] from the current workspace +
/// explorer state. Called event-driven (T17-006) from `cx.observe` on the
/// workspace + explorer, instead of every frame.
/// Open the forwards popover, or the editor when there are no forwards (the
/// statusbar item is hidden then).
fn manage_forwards(
    forwards_view: &Entity<labonair_forwards_ui::ForwardsView>,
    workspace: &Entity<Workspace>,
    cx: &mut Context<AppShell>,
) {
    if forwards_view.read(cx).rows().is_empty() {
        workspace.update(cx, |w, cx| {
            w.handle_forwards_event(
                labonair_forwards::ForwardsUiEvent::New {
                    host_id: None,
                    quick: None,
                },
                cx,
            )
        });
    } else {
        forwards_view.update(cx, |v, cx| v.request_open(cx));
    }
}

pub(crate) fn refresh_live_snapshot(
    workspace: &Entity<Workspace>,
    explorer: &Entity<ExplorerView>,
    bridge: &WorkspaceLiveBridge,
    cx: &App,
) {
    let _span = tracing::trace_span!(target: "labonair::perf", "live_snapshot_recompute").entered();
    let ws = workspace.read(cx);
    bridge.set_snapshot(LiveSnapshot {
        cwd: ws.active_cwd(cx),
        workspace_root: explorer.read(cx).root().map(|p| p.display().to_string()),
        terminal_lines: ws.active_terminal_lines(200, cx),
        ssh_tab_id: ws.active_remote_target(cx).map(|(_, sid)| sid),
        has_terminal: ws.active_is_terminal(cx),
    });
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn bootstrap(
    theme: Entity<ThemeStore>,
    background: Entity<BackgroundStore>,
    notifications: Entity<NotificationCenter>,
    composition: AppComposition,
    tokio: TokioHandle,
    window: &mut Window,
    cx: &mut Context<AppShell>,
) -> AppShell {
    // T18-006: one-time migration of the legacy `barItemPlacements` blob into
    // `statusBarItemPlacements`. Must run before the first `StatusItemRegistry`
    // build (`register_builtin_status_items` below reloads placements right
    // after registering every item).
    match labonair_workspace::status_placements::migrate_legacy_status_bar_placements(
        &labonair_filesystem::paths::config_dir(),
    ) {
        Ok(outcome) => tracing::info!("bar item placement migration: {outcome:?}"),
        Err(err) => tracing::warn!("bar item placement migration failed: {err}"),
    }

    // User theme files: load, watch, and report skipped files (R10-002).
    crate::theme_loader::load_and_watch(&theme, cx);

    cx.observe(&background, |_, _, cx| cx.notify()).detach();

    let registry = Arc::new(TerminalRegistry::new());
    let local_terminal_access = Arc::new(TerminalRegistryAccess::new(registry.clone()));
    let mcp_access = Arc::new(McpSessionAccessAdapter::new(
        composition.mcp().clone(),
        composition.db().clone(),
    ));
    let agent_access_service: Arc<dyn McpSessionAccessService> = mcp_access.clone();
    let mcp_tab_operations: Arc<dyn McpTabOperationService> = mcp_access;
    let mcp_server_access = labonair_mcp_server::McpServerAccess::new(
        composition.ssh().clone(),
        local_terminal_access,
        composition.db().clone(),
        composition.secrets().clone(),
        composition.events().clone(),
    );
    let agent_access =
        cx.new(|_| AgentAccessStore::new(agent_access_service.clone(), tokio.clone()));

    // The Rust `McpState` boots with no persistence of its own — mirror the
    // saved preferences into it once at startup. Port/timeout/auto-revoke first
    // so the listener, if enabled, comes up on the right port.
    {
        let prefs = McpPreferences::load_from(&labonair_filesystem::paths::config_dir());
        agent_access.update(cx, |s, cx| {
            s.hydrate(prefs.bridge_enabled, prefs.notify_on_activity, cx)
        });
        let mcp_server_access = mcp_server_access.clone();
        let mcp_state = composition.mcp().clone();
        tokio.spawn(async move {
            let _ = mcp_set_port(prefs.bridge_port, mcp_server_access.clone(), &mcp_state).await;
            let _ =
                mcp_set_max_command_timeout_secs(prefs.max_command_timeout_secs, &mcp_state).await;
            let _ = mcp_set_auto_revoke_minutes(prefs.auto_revoke_minutes, &mcp_state).await;
            if prefs.bridge_enabled {
                let _ = mcp_set_enabled(true, mcp_server_access, &mcp_state).await;
            }
        });
    }

    // Workspace startup state is loaded and claimed by the Workspace owner on
    // a background executor. The empty compatibility snapshot prevents the
    // constructor from opening a local default tab before that atomic claim.
    let session_snapshot = Some(labonair_workspace::session_v3::SpacesSnapshotV3::new(
        Vec::new(),
        0,
    ));
    // SSH / SFTP / transfers: the in-process services plus, when the user opts
    // in (`terminal.sessionHost = detached`), the background session host's
    // proxies. The router picks per connection and keeps each session on the
    // host it was created on (ADR 0009); in `app` mode it only forwards.
    let routed = crate::session_host::routed_services(&composition, cx);
    let ssh_service: Arc<dyn SshConnectionService> = Arc::new(routed.clone());
    let ssh_pty_service: Arc<dyn SshPtyService> = Arc::new(routed.clone());
    let ssh_remote_service: Arc<dyn SshRemoteCommandService> = Arc::new(routed.clone());
    let ssh_remote_file_service: Arc<dyn SshRemoteFileService> = Arc::new(routed.clone());
    let ssh_forward_service: Arc<dyn SshForwardService> = Arc::new(routed.clone());
    let ssh_tester: Arc<dyn SshConnectionTester> = Arc::new(
        labonair_ssh_transport::contract::SshConnectionTesterAdapter::new(
            composition.trust().clone(),
            composition.db().clone(),
            composition.secrets().clone(),
            composition.events().clone(),
        ),
    );
    let ssh_config: Arc<dyn SshConfigService> = Arc::new(
        labonair_ssh_transport::contract::SshConfigServiceAdapter::new(composition.db().clone()),
    );
    let ssh_event_source: Arc<dyn SshEventSource> = Arc::new(
        labonair_ssh_transport::contract::SshEventSourceAdapter::new(composition.events().clone()),
    );
    let mcp_event_source: Arc<dyn McpEventSource> =
        Arc::new(McpEventSourceAdapter::new(composition.events().clone()));
    let host_manager = {
        let mcp_state_for_host_events = composition.mcp().clone();
        let events_for_host_events = composition.events().clone();
        let host_event_handler = Arc::new(move |event| {
            labonair_mcp_server::revoke_agent_access(
                &mcp_state_for_host_events,
                &events_for_host_events,
                event,
            )
        });
        cx.new(|cx| {
            HostManagerView::new(
                composition.db().clone(),
                composition.secrets().clone(),
                labonair_filesystem::paths::data_dir(),
                Some(host_event_handler),
                ssh_tester,
                ssh_config.clone(),
                tokio.clone(),
                theme.clone(),
                cx,
            )
        })
    };
    let sftp_session_service: Arc<dyn SftpSessionService> = Arc::new(routed.clone());
    let sftp_browser_service: Arc<dyn SftpBrowserService> = Arc::new(routed.clone());
    let transfer_service: Arc<dyn TransferService> = Arc::new(routed);
    let transfer_events: Arc<dyn TransferEventSource> = Arc::new(
        labonair_transfers_ssh::adapter::TransferEventSourceAdapter::new(
            composition.events().clone(),
        ),
    );
    let git_service: Arc<dyn labonair_git::GitService> =
        Arc::new(labonair_git_transport::GitTransportService::new(
            composition.ssh().clone(),
            composition.events().clone(),
        ));
    let git_graph_service: Arc<dyn labonair_git::GitGraphService> =
        Arc::new(labonair_git_transport::GitGraphTransportService::new(
            composition.ssh().clone(),
            composition.events().clone(),
        ));
    let transfers = cx.new(|cx| {
        TransfersView::new(
            transfer_service.clone(),
            transfer_events,
            tokio.clone(),
            theme.clone(),
            cx,
        )
    });
    // Workspace/Terminal render a background layer but must not depend on
    // `labonair-background` for image storage/import/decoding (B02): inject
    // the narrow presentation capability instead of the concrete store.
    let background_host = labonair_background::host(&background, cx);
    let workspace = cx.new(|cx| {
        Workspace::new(
            registry,
            theme.clone(),
            background_host,
            ssh_service.clone(),
            ssh_pty_service.clone(),
            ssh_remote_service.clone(),
            ssh_remote_file_service.clone(),
            ssh_forward_service.clone(),
            sftp_session_service.clone(),
            sftp_browser_service.clone(),
            git_service.clone(),
            git_graph_service.clone(),
            ssh_event_source,
            mcp_event_source,
            agent_access_service,
            mcp_tab_operations,
            transfer_service,
            tokio.clone(),
            agent_access.clone(),
            {
                // Workspace's continuous host-data needs (picker rows, tunnel
                // status) still go through this narrow `HostView` contract;
                // separately, `host_manager.clone()` below hands Workspace the
                // concrete entity too, for rendering the `Hosts` tab body
                // (supersedes R08-012, which avoided that — see host-manager
                // window→tab migration).
                let hm = host_manager.clone();
                labonair_hosts_host::HostView::new(
                    {
                        let hm = hm.clone();
                        move |cx| hm.read(cx).host_ids()
                    },
                    {
                        let hm = hm.clone();
                        move |id, cx| hm.read(cx).host_name(id)
                    },
                    {
                        let hm = hm.clone();
                        move |id, cx| hm.read(cx).route_labels(id)
                    },
                    {
                        let hm = hm.clone();
                        move |cx| hm.read(cx).picker_rows()
                    },
                    {
                        let hm = hm.clone();
                        move |n, cx| hm.read(cx).recent_picker_rows(n)
                    },
                    {
                        let hm = hm.clone();
                        move |id, status, cx| {
                            hm.update(cx, |h, cx| h.set_status(id, status, cx));
                        }
                    },
                    {
                        let hm = hm.clone();
                        move |states, cx| {
                            hm.update(cx, |h, cx| h.set_forward_states(states, cx));
                        }
                    },
                    {
                        let hm = hm.clone();
                        move |host_id, cx| hm.read(cx).saved_forwards(host_id)
                    },
                    move |host_id, forward, cx| {
                        hm.update(cx, |h, cx| h.save_forward(host_id, forward, cx));
                    },
                )
            },
            host_manager.clone(),
            session_snapshot,
            window,
            cx,
        )
    });
    workspace.update(cx, |workspace, cx| workspace.start_shared_storage(cx));
    let forwards_view = cx.new(|_| labonair_forwards_ui::ForwardsView::new());
    // Workspace emits intent for cross-surface navigation it can't present
    // itself (the project-folder picker is a native OS dialog).
    cx.subscribe_in(&workspace, window, {
        let forwards_view = forwards_view.clone();
        move |this, _, event: &WorkspaceEvent, _window, cx| match event {
            WorkspaceEvent::OpenProject => open_project_picker(this.workspace.clone(), cx),
            WorkspaceEvent::NewProjectSpace => new_project_space_picker(this.workspace.clone(), cx),
            WorkspaceEvent::OpenHosts => {
                labonair_settings_ui::open_settings_window(Some("hosts"), cx)
            }
            WorkspaceEvent::OpenLanguagePicker => {
                this.show_command_palette(Some(CommandSubmenu::EditorLanguage), _window, cx)
            }
            WorkspaceEvent::OpenForwardEditor {
                host_id,
                quick,
                edit,
            } => {
                this.open_forward_editor(host_id.clone(), quick.clone(), edit.clone(), _window, cx)
            }
            WorkspaceEvent::ManageForwards => manage_forwards(&forwards_view, &this.workspace, cx),
            WorkspaceEvent::OpenForwardPrompt(id) => {
                this.open_forward_prompt(id.clone(), _window, cx)
            }
            WorkspaceEvent::QuitConfirmed { stop_all } => {
                if *stop_all {
                    finalize_quit(&this.workspace, _window, cx, false);
                    this.workspace
                        .update(cx, |w, cx| w.quit_and_stop_all_sessions(cx));
                } else {
                    finalize_quit(&this.workspace, _window, cx, true);
                    _window.remove_window();
                }
            }
            WorkspaceEvent::ManageTerminals => {
                this.show_command_palette(Some(CommandSubmenu::Terminals), _window, cx)
            }
            WorkspaceEvent::DiffCursorFile(_) => {}
        }
    })
    .detach();
    // Shell re-render on workspace change — keeps the `.when(can_split)` action
    // bindings in `render` in sync with the active tab.
    cx.observe(&workspace, |_, _, cx| cx.notify()).detach();

    // Route the Transfers UI completion signal to the SFTP pane refresh. The
    // transfer view emits only the typed event (`docs/registries.md`); the
    // composition root owns the Workspace-side wiring so `transfers-ui` does
    // not depend on `labonair-workspace`.
    cx.subscribe(&transfers, {
        let workspace = workspace.clone();
        move |_this, _transfers, event: &TransferUiEvent, cx| {
            let TransferUiEvent::Completed {
                session_id,
                direction,
            } = event;
            workspace.update(cx, |workspace, cx| {
                workspace.refresh_sftp_after_transfer(session_id, *direction, cx);
            });
        }
    })
    .detach();

    // Forwards statusbar item: the workspace snapshot feeds the view; the
    // view's typed requests are performed by the workspace (ADR 0016).
    cx.subscribe(&forwards_view, {
        let workspace = workspace.clone();
        move |_this, _view, event: &labonair_forwards::ForwardsUiEvent, cx| {
            // The popover footer ("Manage in Hosts") opens the Hosts page.
            if matches!(event, labonair_forwards::ForwardsUiEvent::Manage { .. }) {
                labonair_settings_ui::open_settings_window(Some("hosts"), cx);
                return;
            }
            workspace.update(cx, |w, cx| w.handle_forwards_event(event.clone(), cx));
        }
    })
    .detach();
    cx.observe_in(&workspace, window, |this, _, window, cx| {
        this.sync_forward_prompt_modal(window, cx)
    })
    .detach();
    cx.observe(&workspace, {
        let forwards_view = forwards_view.clone();
        move |_this, workspace, cx| {
            let rows = {
                let w = workspace.read(cx);
                labonair_forwards_ui::build_rows(w.forwards(), |id| w.forward_host_label(id, cx))
            };
            forwards_view.update(cx, |view, cx| view.set_rows(rows, cx));
        }
    })
    .detach();

    let git_panel =
        cx.new(|cx| GitPanelView::new(git_service.clone(), tokio.clone(), theme.clone(), cx));
    // DiffView cursor → Source Control selection (spec §9).
    cx.subscribe_in(&workspace, window, {
        let git_panel = git_panel.clone();
        move |_, _, event: &WorkspaceEvent, _window, cx| {
            if let WorkspaceEvent::DiffCursorFile(path) = event {
                git_panel.update(cx, |panel, cx| panel.reveal_path(path, cx));
            }
        }
    })
    .detach();
    // Source Control emits neutral requests; the workspace owns each surface's
    // lifecycle and idempotent open/focus behavior.
    cx.subscribe_in(
        &git_panel,
        window,
        |this, _, event: &ScmEvent, _window, cx| match event {
            ScmEvent::OpenProjectDiff(req) => {
                let req = req.clone();
                this.workspace
                    .update(cx, |w, cx| w.open_project_diff(req, cx));
            }
            ScmEvent::OpenGitGraph => {
                this.workspace.update(cx, |w, cx| w.open_git_graph_tab(cx));
            }
        },
    )
    .detach();

    let git_graph =
        cx.new(|cx| GitGraphView::new(git_graph_service, tokio.clone(), theme.clone(), cx));
    // The workspace renders the Git Graph as a `TabKind::GitGraph` tab — share
    // this single entity so the app-shell keeps feeding it the active CWD.
    workspace.update(cx, |w, _cx| w.set_git_graph(git_graph.clone()));

    // Git Graph → workspace Diff tab. The panel no longer renders commit diffs
    // inline; "View Changes" emits a neutral request the workspace opens as the
    // single read-only Diff item (mirrors the Source-Control panel's flow).
    cx.subscribe_in(
        &git_graph,
        window,
        |this, _, event: &labonair_panel_git_graph::GitGraphEvent, _window, cx| match event {
            labonair_panel_git_graph::GitGraphEvent::OpenCommitDiff {
                repo_root,
                session_id,
                hash,
                subject,
            } => {
                let req = labonair_panel::ProjectDiffRequest {
                    repo_root: repo_root.clone(),
                    session_id: session_id.clone(),
                    source: labonair_panel::DiffSource::Commit {
                        hash: hash.clone(),
                        subject: subject.clone(),
                    },
                    files: Vec::new(),
                    selected: None,
                    mode: labonair_panel::ProjectDiffMode::Unified,
                };
                this.workspace
                    .update(cx, |w, cx| w.open_project_diff(req, cx));
            }
        },
    )
    .detach();

    // The one settings -> theme bridge (ADR 0017): applies the persisted
    // state now and re-derives colour mode, typography, metrics and themes on
    // every `SettingsStore` change, whoever wrote it.
    labonair_theme_ui::install_settings_bridge(&theme, cx);
    cx.observe(&host_manager, |_, _, cx| cx.notify()).detach();
    let main_window = window.window_handle();
    let forwards_for_manage = forwards_view.clone();
    cx.subscribe(
        &host_manager,
        move |this, _, event: &HostManagerEvent, cx| {
            let request = match event {
                HostManagerEvent::Open(request) => request,
                HostManagerEvent::ForwardAction {
                    forward_id, action, ..
                } => {
                    let id = labonair_ssh::ForwardId(forward_id.clone());
                    let event = match action {
                        ForwardAction::Start => labonair_forwards::ForwardsUiEvent::Toggle(id),
                        ForwardAction::Stop => labonair_forwards::ForwardsUiEvent::Close(id),
                    };
                    this.workspace
                        .update(cx, |w, cx| w.handle_forwards_event(event, cx));
                    return;
                }
                HostManagerEvent::EditForward { host_id, edit } => {
                    this.workspace.update(cx, |w, cx| {
                        w.request_forward_editor(host_id.clone(), edit.clone(), cx)
                    });
                    return;
                }
                HostManagerEvent::ForwardsSaved { host_id, forwards } => {
                    this.workspace
                        .update(cx, |w, cx| w.apply_saved_forwards(host_id, forwards, cx));
                    return;
                }
                HostManagerEvent::ManageForwards { .. } => {
                    manage_forwards(&forwards_for_manage, &this.workspace, cx);
                    return;
                }
            };
            this.workspace.update(cx, |workspace, cx| {
                workspace.enqueue_host_request(request.clone(), cx)
            });
            // The Hosts page lives in the Settings window; the new connection
            // opens as a tab in the main window, so bring it forward.
            let _ = main_window.update(cx, |_, main_window, _| main_window.activate_window());
        },
    )
    .detach();
    // Auto-updater (T15-005). Create its owner entity before composing the
    // command registry so its command handler can be registered at startup.
    let updater = cx.new(|cx| UpdaterView::new(tokio.clone(), theme.clone(), cx));
    if GeneralSettings::try_get(cx)
        .map(|s| s.check_for_updates())
        .unwrap_or(true)
    {
        updater.update(cx, |u, cx| u.run_check(false, cx));
    }

    let command_palette = cx.new(|cx| CommandPalette::new(theme.clone(), workspace.clone(), cx));
    cx.subscribe_in(
        &command_palette,
        window,
        |this, _, event: &PaletteEvent, window, cx| {
            this.handle_palette_event(event.clone(), window, cx);
        },
    )
    .detach();

    // `keymap.json` (T19-008): load + merge + bind, publish the display
    // global, then live-watch the file so an edit takes effect with no
    // restart. Must run after the theme/prefs wiring above so a startup
    // banner (if the shipped default asset somehow fails to parse) has a
    // notification center to post into.
    // Build the command metadata and behaviour registry before keymap loading:
    // default shortcut resolution must use the same descriptors that the
    // palette receives later.
    let shell = cx.entity();
    let search_shell = shell.clone();
    let search_toggle: labonair_workspace::command_provider::SearchToggleHandler =
        Rc::new(move |window: &mut Window, app: &mut App| {
            search_shell.update(app, |shell, cx| shell.toggle_search_overlay(window, cx));
        });
    let file_finder_shell = shell.clone();
    let file_finder_toggle: labonair_workspace::command_provider::FileFinderToggleHandler =
        Rc::new(move |window: &mut Window, app: &mut App| {
            file_finder_shell.update(app, |shell, cx| shell.toggle_file_finder(window, cx));
        });
    let onboarding_shell = shell.clone();
    let onboarding_open: labonair_onboarding::command_provider::OpenHandler =
        Rc::new(move |window: &mut Window, app: &mut App| {
            onboarding_shell.update(app, |shell, cx| shell.open_onboarding(true, window, cx));
        });
    let palette_shell = shell;
    let host_picker_shell = palette_shell.clone();
    let palette_toggle: labonair_command_palette::command_provider::ToggleHandler =
        Rc::new(move |window: &mut Window, app: &mut App| {
            palette_shell.update(app, |shell, cx| shell.toggle_command_palette(window, cx));
        });
    let clear_palette_history: labonair_command_palette::command_provider::ClearHistoryHandler = {
        let palette = command_palette.clone();
        Rc::new(move |_window: &mut Window, app: &mut App| {
            palette.update(app, |palette, cx| palette.clear_history(cx));
        })
    };
    let palette_handlers = labonair_command_palette::command_provider::PaletteHandlers {
        toggle: palette_toggle,
        clear_history: clear_palette_history,
    };
    let host_picker: labonair_hosts_ui::command_provider::HostPickerHandler =
        Rc::new(move |sftp: bool, window: &mut Window, app: &mut App| {
            host_picker_shell.update(app, |shell, cx| {
                let page = if sftp {
                    CommandSubmenu::SftpHosts
                } else {
                    CommandSubmenu::Hosts
                };
                shell.show_command_palette(Some(page), window, cx);
            });
        });
    let mut command_registry = crate::commands::register_builtin_commands_for(
        &workspace,
        &updater,
        palette_handlers,
        search_toggle,
        file_finder_toggle,
        host_picker,
        onboarding_open,
    );
    crate::keymap_loader::reload_and_apply(cx, &command_registry);
    crate::keymap_loader::watch(cx, command_registry.clone());
    set_settings_deps(
        settings_services(
            cx.entity(),
            window.window_handle(),
            host_manager.clone(),
            cx,
        ),
        tokio.clone(),
        cx,
    );
    // Snippets no longer holds the workspace entity (R08-003): it runs
    // snippets through this narrow execution-host contract wired to the
    // active Workspace.
    let snippet_exec_host = {
        let ws = workspace.clone();
        labonair_snippets_host::SnippetExecutionHost::new(
            {
                let ws = ws.clone();
                move |command, cx| {
                    ws.update(cx, |w, cx| w.inject_into_active_terminal(command, cx));
                }
            },
            {
                let ws = ws.clone();
                move |cwd, command, window, cx| {
                    ws.update(cx, |w, cx| w.run_snippet_local(cwd, command, window, cx));
                }
            },
            {
                let ws = ws.clone();
                move |host_id, command, window, cx| {
                    ws.update(cx, |w, cx| {
                        w.run_snippet_ssh_terminal(host_id, command, window, cx)
                    });
                }
            },
            move |host_id, cx| ws.read(cx).ssh_session_for_host(host_id),
        )
    };
    let snippets = cx.new(|cx| {
        let ssh_executor =
            std::sync::Arc::new(labonair_snippets_ssh::exec::SshSnippetExecutor::new(
                composition.ssh().clone(),
                composition.snippet_run().clone(),
            ));
        SnippetsView::new(
            composition.db().clone(),
            tokio.clone(),
            theme.clone(),
            snippet_exec_host,
            ssh_executor,
            cx,
        )
    });

    // Dynamic palette actions are contributed by their owning capabilities.
    // The shell supplies only narrow composition callbacks for operations
    // that cross an entity boundary (for example opening a host in the
    // workspace). It does not decode feature-specific action variants.
    labonair_workspace::command_provider::register_palette_action_handlers(
        command_registry.palette_action_handlers_mut(),
        &workspace,
    );
    labonair_workspace::command_provider::register_forwards_palette_handlers(
        command_registry.palette_action_handlers_mut(),
        &workspace,
    );
    let host_workspace = workspace.clone();
    let open_host: labonair_hosts_ui::command_provider::HostOpenHandler =
        Rc::new(move |request, window, cx| {
            host_workspace.update(cx, |workspace, cx| {
                workspace.open_host_request(request, window, cx);
            });
        });
    labonair_hosts_ui::command_provider::register_palette_action_handlers(
        command_registry.palette_action_handlers_mut(),
        open_host,
    );
    labonair_settings::command_provider::register_palette_action_handlers(
        command_registry.palette_action_handlers_mut(),
    );
    labonair_theme_ui::command_provider::register_palette_action_handlers(
        command_registry.palette_action_handlers_mut(),
        &theme,
    );
    labonair_panel_scm::register_palette_action_handlers(
        command_registry.palette_action_handlers_mut(),
        &git_panel,
    );
    labonair_panel_snippets::register_palette_action_handlers(
        command_registry.palette_action_handlers_mut(),
        &snippets,
    );

    // The AI live-bridge stays wired to the workspace (snapshot feed + command
    // drain below) even though the frontend AI panel is parked — the bridge is
    // the reusable seam for the AI-system rebuild.
    let live_bridge = WorkspaceLiveBridge::new();

    // Explorer no longer holds the workspace entity (R07-004): it opens files,
    // terminals and previews through this narrow host contract, and the
    // observer below re-notifies it when the active editor changes.
    let explorer_remote = Arc::new(crate::explorer_service::SftpExplorerService::new(
        sftp_session_service.clone(),
        sftp_browser_service.clone(),
    ));
    let explorer_host = {
        let ws = workspace.clone();
        labonair_explorer_host::ExplorerHost::with_remote_service(
            {
                let ws = ws.clone();
                move |path, peek, window, cx| {
                    ws.update(cx, |w, cx| w.open_file(path, peek, window, cx));
                }
            },
            {
                let ws = ws.clone();
                move |cwd, window, cx| {
                    ws.update(cx, |w, cx| w.new_terminal_tab_in(Some(cwd), window, cx));
                }
            },
            {
                let ws = ws.clone();
                move |target, window, cx| {
                    ws.update(cx, |w, cx| w.open_preview(target, window, cx));
                }
            },
            {
                let ws = ws.clone();
                move |cx| ws.read(cx).active_file_path(cx)
            },
            explorer_remote,
        )
        .with_open_remote_file({
            let ws = ws.clone();
            move |ssh_id, path, _window, cx| {
                ws.update(cx, |w, cx| w.open_remote_file(ssh_id, path, cx));
            }
        })
        .with_open_remote_terminal({
            let ws = ws.clone();
            move |ssh_id, dir, window, cx| {
                ws.update(cx, |w, cx| w.cd_ssh_terminal(&ssh_id, &dir, window, cx));
            }
        })
        .with_follow(
            {
                let ws = ws.clone();
                move |cx| ws.read(cx).explorer_follows(cx)
            },
            move |cx| ws.update(cx, |w, cx| w.toggle_explorer_follow(cx)),
        )
    };
    let explorer = cx.new(|cx| ExplorerView::new(theme.clone(), explorer_host, tokio.clone(), cx));
    cx.subscribe_in(
        &explorer,
        window,
        |this, _, event: &ExplorerEvent, _window, cx| match event {
            ExplorerEvent::OpenDestination => {
                this.workspace
                    .update(cx, |workspace, cx| workspace.open_panel("explorer", cx));
            }
        },
    )
    .detach();

    // Project identity is authoritative; standalone falls back to the active
    // terminal's cwd and then $HOME. When the active tab is a connected SSH
    // terminal, the root is that host's remote cwd instead (`explorer_root`).
    {
        let (root, ssh_id) = workspace.read(cx).explorer_root(cx).unzip();
        explorer.update(cx, |e, cx| e.set_root_str(root, ssh_id.flatten(), cx));
    }
    cx.observe(&workspace, {
        let explorer = explorer.clone();
        move |_, workspace, cx| {
            let (root, ssh_id) = workspace.read(cx).explorer_root(cx).unzip();
            explorer.update(cx, |e, cx| {
                e.set_root_str(root, ssh_id.flatten(), cx);
                e.notify_active_file_changed(cx);
                cx.notify();
            });
        }
    })
    .detach();
    cx.observe(&workspace, {
        let git_panel = git_panel.clone();
        let git_graph = git_graph.clone();
        move |_, workspace, cx| {
            let root = workspace.read(cx).git_root(cx);
            git_panel.update(cx, |g, cx| g.set_root(root.clone(), cx));
            git_graph.update(cx, |g, cx| g.set_root(root, cx));
        }
    })
    .detach();
    {
        let root = workspace.read(cx).git_root(cx);
        git_panel.update(cx, |g, cx| g.set_root(root.clone(), cx));
        git_graph.update(cx, |g, cx| g.set_root(root, cx));
    }

    // AI live-bridge snapshot — event-driven refresh (T17-006). The command
    // queue is drained by a light background poll below.
    refresh_live_snapshot(&workspace, &explorer, &live_bridge, cx);
    cx.observe(&workspace, {
        let workspace = workspace.clone();
        let explorer = explorer.clone();
        let bridge = live_bridge.clone();
        move |_, _, cx| refresh_live_snapshot(&workspace, &explorer, &bridge, cx)
    })
    .detach();
    cx.observe(&explorer, {
        let workspace = workspace.clone();
        let explorer = explorer.clone();
        let bridge = live_bridge.clone();
        move |_, _, cx| refresh_live_snapshot(&workspace, &explorer, &bridge, cx)
    })
    .detach();
    let live_drain = cx.spawn(async move |this, cx| loop {
        cx.background_executor().timer(LIVE_DRAIN_INTERVAL).await;
        let ok = this
            .update(cx, |this, cx| {
                let cmds = this.live_bridge.drain_commands();
                if !cmds.is_empty() {
                    this.workspace.update(cx, |w, cx| {
                        for cmd in cmds {
                            w.apply_live_command(cmd, cx);
                        }
                    });
                }
            })
            .is_ok();
        if !ok {
            break;
        }
    });

    // Persist the final window geometry on close (the throttled per-render save
    // covers force-quit within the last second).
    window.on_window_should_close(cx, {
        let workspace = workspace.clone();
        move |window, cx| {
            let confirm_quit = WorkspaceSettings::try_get(cx)
                .map(|s| s.confirm_quit_with_active_sessions())
                .unwrap_or(true);
            // Vetoes the close and opens the confirmation dialog; its buttons
            // finish through `WorkspaceEvent::QuitConfirmed`.
            if workspace.update(cx, |w, cx| w.request_quit(confirm_quit, window, cx)) {
                return false;
            }
            finalize_quit(&workspace, window, cx, true);
            true
        }
    });

    // The Tabs sidebar panel is owned by `labonair-workspace` (it renders the
    // workspace tab list); composition only creates the view and forwards its
    // contribution like the other panel owners.
    let tabs_panel = cx.new(|cx| {
        labonair_workspace::tabs_panel::TabsPanel::new(workspace.clone(), theme.clone(), cx)
    });

    // Each panel owner builds its typed contribution; composition only inserts
    // the contributions into the shared workspace registry.
    let panel_contributions = [
        labonair_panel_explorer::panel_registration(&explorer, cx),
        labonair_panel_scm::panel_registration(&git_panel, cx),
        labonair_panel_snippets::panel_registration(&snippets, cx),
        labonair_workspace::tabs_panel::tabs_panel_registration(&tabs_panel, cx),
    ];
    workspace.update(cx, |workspace, _cx| {
        let registry = workspace.panel_registry_mut();
        for contribution in panel_contributions {
            registry.register(contribution);
        }
    });

    // Build the three docks from the workspace-owned layout file. The app
    // startup migration has already moved legacy Settings values there.
    let layout = labonair_workspace::layout::load();
    workspace.update(cx, |w, cx| {
        w.set_primary_dock(layout.primary_position());
        w.init_docks(&layout.docks_json(), window, cx);
        // Place / remove the Tabs panel to match `tabsLocation`.
        w.sync_tabs_in_sidebar(cx);
    });

    // Keep the Tabs panel's dock membership in sync when `tabsLocation`
    // changes at runtime, and push the live-tunable `terminal` settings
    // (scrollback depth, cursor shape/blink/interval, word separators,
    // opacity) into every open terminal pane. The generated Settings fields
    // write straight to `SettingsStore`, so the observer is what keeps these
    // live for already-open terminals.
    if cx.has_global::<labonair_settings::SettingsStore>() {
        let workspace_for_settings = workspace.clone();
        cx.observe_global::<labonair_settings::SettingsStore>(move |_, cx| {
            workspace_for_settings.update(cx, |w, cx| {
                w.sync_tabs_in_sidebar(cx);
                w.reapply_terminal_settings(cx);
            });
        })
        .detach();
    }

    // Populate the status-bar item registry, then build the `StatusBar` view.
    register_builtin_status_items(
        &workspace,
        &theme,
        &notifications,
        &updater,
        &agent_access,
        &transfers,
        &forwards_view,
        cx,
    );
    let status_bar = cx.new(|cx| StatusBar::new(workspace.clone(), theme.clone(), cx));
    let notification_toasts =
        labonair_notifications::toast_overlay_registration(&notifications, &theme, cx);

    let key_sequence_hints =
        cx.new(|cx| labonair_keymap_ui::hints::KeySequenceHints::new(theme.clone(), window, cx));

    let modal_layer = cx.new(|_| ModalLayer::new());
    let titlebar = cx.new(|cx| Titlebar::new(theme.clone(), workspace.clone(), cx));
    cx.subscribe_in(
        &titlebar,
        window,
        |this, _, event: &TitlebarEvent, window, cx| match event {
            TitlebarEvent::Settings => {
                labonair_settings_ui::open_settings_window(None, cx);
            }
            TitlebarEvent::Keymap => {
                let descriptors = this.command_registry.descriptors();
                this.workspace.update(cx, |workspace, cx| {
                    workspace.open_keymap_tab(descriptors, window, cx);
                });
            }
            TitlebarEvent::Hosts => {
                labonair_settings_ui::open_settings_window(Some("hosts"), cx);
            }
            TitlebarEvent::Palette(page) => {
                this.show_command_palette(Some(*page), window, cx);
            }
        },
    )
    .detach();

    // `git_graph` is not kept on the shell: the workspace owns the shared
    // `Entity<GitGraphView>` (via `set_git_graph`) and the CWD-feed closure
    // above captured its own clone.
    let panels = ShellPanels {
        git_panel,
        snippets,
        updater,
        command_palette,
    };

    let onboarding = crate::onboarding::Onboarding::new(
        labonair_onboarding::OnboardingServices {
            theme: theme.clone(),
            tokio: tokio.clone(),
            ssh_config,
            existing_host_names: {
                let host_manager = host_manager.clone();
                Rc::new(move |cx: &App| {
                    host_manager
                        .read(cx)
                        .picker_rows()
                        .into_iter()
                        .map(|row| row.name)
                        .collect()
                })
            },
            on_hosts_imported: {
                let host_manager = host_manager.clone();
                Rc::new(move |cx: &mut App| host_manager.update(cx, |hosts, cx| hosts.reload(cx)))
            },
        },
        labonair_filesystem::paths::data_dir().join("onboarding.json"),
    );

    // OS-notification clicks: the handler may fire off the GPUI thread, so it
    // only queues the target; a foreground poll applies it (ADR 0014).
    let os_clicks: std::sync::Arc<std::sync::Mutex<Vec<String>>> = Default::default();
    {
        let queue = os_clicks.clone();
        labonair_notifications::set_os_click_handler(move |target| {
            if let Ok(mut q) = queue.lock() {
                q.push(target);
            }
        });
        let workspace = workspace.clone();
        let handle = window.window_handle();
        cx.spawn(async move |_, cx| loop {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(250))
                .await;
            let targets: Vec<String> = os_clicks
                .lock()
                .map(|mut q| std::mem::take(&mut *q))
                .unwrap_or_default();
            for target in targets {
                let workspace = workspace.clone();
                let _ = cx.update_window(handle, |_, window, cx| {
                    window.activate_window();
                    workspace.update(cx, |ws, cx| {
                        ws.open_os_notification_target(&target, window, cx);
                    });
                });
            }
        })
        .detach();
    }

    let shell = AppShell::from_parts(
        theme,
        background,
        workspace,
        titlebar,
        panels,
        status_bar,
        notification_toasts,
        key_sequence_hints,
        command_registry,
        modal_layer,
        live_bridge,
        live_drain,
        onboarding,
        cx,
    );
    shell.start_onboarding(window, cx);
    shell
}

/// The one quit finalizer: persist the window geometry, commit the shared
/// Workspace lease (bounded) and flush queued settings writes. The stop-all
/// path releases the lease itself after stopping the host.
pub(crate) fn finalize_quit(
    workspace: &Entity<Workspace>,
    window: &Window,
    cx: &mut App,
    release_lease: bool,
) {
    if let WindowBounds::Windowed(bounds) = window.window_bounds() {
        window_state::save(bounds);
    }
    if release_lease {
        workspace.update(cx, |workspace, cx| workspace.release_shared_lease(cx));
    }
    flush_user_settings_writes();
}
