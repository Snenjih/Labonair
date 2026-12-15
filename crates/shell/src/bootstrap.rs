// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Startup wiring for [`AppShell`].
//!
//! [`bootstrap`] builds every child entity (workspace, panels, palette,
//! updater, docks, status bar, modal layer, titlebar), runs the
//! ordered startup sequence (MCP-prefs hydrate → session snapshot → theme
//! preference → `apply_prefs_to_theme` → keybinds → settings deps → updater
//! check) and wires the reactive edges between the child entities.
//!
//! Ordering is load-bearing: MCP port before MCP
//! enable, theme preference before the first render, session snapshot before
//! the default tabs.

use std::{
    rc::Rc,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};

use gpui::{
    App, AppContext, AsyncApp, Context, Entity, PathPromptOptions, Task, Window, WindowBounds,
};
use labonair_hosts_ui::{HostManagerEvent, HostManagerServices, HostManagerView};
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
    SshRemoteCommandService, SshRemoteFileService,
};
use labonair_terminal::TerminalRegistry;
use labonair_transfers::{TransferEventSource, TransferService};
use labonair_transfers_ui::{TransferUiEvent, TransfersView};
use tokio::runtime::Handle as TokioHandle;

use labonair_command_palette::{CommandPalette, CommandSubmenu, PaletteEvent};
use labonair_commands::Commands;
use labonair_commands_core::{Actor, CommandError, CommandTarget};
use labonair_panel_explorer::{ExplorerEvent, ExplorerView};
use labonair_panel_git_graph::GitGraphView;
use labonair_panel_scm::GitPanelView;
use labonair_panel_snippets::SnippetsView;
use labonair_settings::{
    flush_user_settings_writes, GeneralSettings, Settings as _, WorkspaceSettings,
};
use labonair_settings_ui::set_settings_deps;
use labonair_workspace::agent_access::AgentAccessStore;
use labonair_workspace::modal_layer::ModalLayer;
use labonair_workspace::status_bar::StatusBar;

use crate::app_shell::{AppShell, ShellPanels, ShellParts};
use crate::composition::AppComposition;
use crate::control_loop::{ControlAction, ControlCommandRequest};
use crate::local_terminal_access::TerminalRegistryAccess;
use crate::settings_services::settings_services;
use crate::status_items::{register_builtin_status_items, StatusItemViews};
use crate::theme::ThemeStore;
use crate::titlebar::{Titlebar, TitlebarEvent};
use crate::updater::{RestartRequested, UpdaterView};
use crate::window_state;
use crate::workspace::{
    QuitKind, Workspace, WorkspaceEvent, WorkspaceRuntime, WorkspaceServices, WorkspaceShared,
};
use labonair_background::BackgroundStore;

/// Internal owner-routed command client used by the trusted Lua worker.
#[derive(Clone, Copy, Default)]
pub struct ScriptCommandClient;

impl gpui::Global for ScriptCommandClient {}

impl ScriptCommandClient {
    pub fn invoke(
        &self,
        cx: &mut AsyncApp,
        command: String,
        args: serde_json::Value,
        target: CommandTarget,
        cancel: Arc<AtomicBool>,
    ) -> Task<Result<serde_json::Value, CommandError>> {
        let background = cx.background_executor().clone();
        cx.spawn(async move |cx| {
            if cancel.load(Ordering::Acquire) {
                return Err(CommandError::cancelled());
            }
            let dispatch = cx
                .update(|cx| {
                    let id = cx
                        .try_global::<Commands>()
                        .and_then(|commands| commands.descriptor_by_name(&command))
                        .map(|descriptor| descriptor.id);
                    match id {
                        Some(id) => {
                            labonair_commands::dispatch(cx, id, args, Actor::Automation, target)
                        }
                        None => Task::ready(Err(CommandError::unavailable(format!(
                            "unknown command `{command}`"
                        )))),
                    }
                })
                .map_err(|_| CommandError::unavailable("the application is shutting down"))?;
            let cancelled = async move {
                while !cancel.load(Ordering::Acquire) {
                    background.timer(Duration::from_millis(10)).await;
                }
            };
            futures::pin_mut!(dispatch);
            futures::pin_mut!(cancelled);
            match futures::future::select(dispatch, cancelled).await {
                futures::future::Either::Left((result, _)) => result,
                futures::future::Either::Right(((), _)) => Err(CommandError::cancelled()),
            }
        })
    }

    pub fn list(
        &self,
        cx: &mut AsyncApp,
        kind: &'static str,
        cancel: Arc<AtomicBool>,
    ) -> Task<Result<serde_json::Value, CommandError>> {
        let command = match kind {
            "space" => "space::List",
            "tab" => "tab::List",
            "pane" => "pane::List",
            _ => {
                return Task::ready(Err(CommandError::bad_args(format!(
                    "workspace list kind `{kind}` is invalid"
                ))));
            }
        };
        self.invoke(
            cx,
            command.into(),
            serde_json::json!({}),
            CommandTarget::default(),
            cancel,
        )
    }
}

pub fn script_command_client(cx: &gpui::App) -> Option<ScriptCommandClient> {
    cx.try_global::<ScriptCommandClient>().cloned()
}

async fn send_control_action(
    sender: &tokio::sync::mpsc::Sender<ControlCommandRequest>,
    action: ControlAction,
) -> Result<serde_json::Value, labonair_control::ErrorObject> {
    let (reply, result) = tokio::sync::oneshot::channel();
    sender
        .send(ControlCommandRequest { action, reply })
        .await
        .map_err(|_| labonair_control::ErrorObject {
            code: "unavailable".into(),
            message: "the app command dispatcher is unavailable".into(),
            data: None,
        })?;
    result.await.map_err(|_| labonair_control::ErrorObject {
        code: "unavailable".into(),
        message: "the app closed before the request completed".into(),
        data: None,
    })?
}

struct ShellDispatch(tokio::sync::mpsc::Sender<ControlCommandRequest>);

impl ShellDispatch {
    fn send(&self, action: ControlAction) -> labonair_control::ControlFuture {
        let sender = self.0.clone();
        Box::pin(async move { send_control_action(&sender, action).await })
    }
}

impl labonair_control::ControlDispatch for ShellDispatch {
    fn run(
        &self,
        command: String,
        args: serde_json::Value,
        target: labonair_commands_core::CommandTarget,
        timeout_ms: u64,
    ) -> labonair_control::ControlFuture {
        self.send(ControlAction::Run {
            command,
            args,
            target,
            timeout_ms,
        })
    }

    fn describe(&self) -> labonair_control::ControlFuture {
        self.send(ControlAction::Commands)
    }
}

fn control_service(
    events: labonair_automation_core::EventHub,
    commands: tokio::sync::mpsc::Sender<ControlCommandRequest>,
) -> labonair_control::ControlService {
    let service = labonair_control::ControlService::new(events.clone());
    let dispatch: labonair_control::Dispatch = Arc::new(ShellDispatch(commands.clone()));
    if let Err(error) = service.set_dispatch(dispatch.clone()) {
        tracing::error!(%error, "could not connect the command dispatcher");
    }
    if let Err(error) =
        labonair_terminal::control_methods::register_control_methods(&service, &dispatch, events)
    {
        tracing::error!(%error, "could not register terminal wait method");
    }
    service
}

fn sync_control_server(
    composition: &AppComposition,
    tokio: &TokioHandle,
    commands: tokio::sync::mpsc::Sender<ControlCommandRequest>,
    cx: &App,
) {
    let enabled = GeneralSettings::try_get(cx).is_some_and(|settings| {
        settings.control_socket() == labonair_settings::content::general::ControlSocketSetting::On
    });
    let manager = composition.control_server().clone();
    let events = composition.automation_events().clone();
    let service = control_service(events, commands);
    let data_dir = labonair_filesystem::paths::data_dir();
    tokio.spawn(async move {
        if let Err(error) = manager.set_enabled(enabled, data_dir, service).await {
            tracing::warn!(%error, "could not update the automation control socket");
        }
    });
}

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
                                Notification::problem(
                                    &crate::problems::OPEN_PROJECT,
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
                        center.push(
                            Notification::problem(&crate::problems::OPEN_PROJECT, message),
                            cx,
                        );
                    });
                });
            }
            Ok(Ok(None)) | Err(_) => {}
        }
    })
    .detach();
}

/// Same platform picker as [`open_project_picker`], but the resolved folder
/// creates and switches to a *new* Space instead of re-rooting the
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
                                Notification::problem(
                                    &crate::problems::NEW_SPACE,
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
                        center.push(
                            Notification::problem(&crate::problems::NEW_SPACE, message),
                            cx,
                        );
                    });
                });
            }
            Ok(Ok(None)) | Err(_) => {}
        }
    })
    .detach();
}

/// Open the forwards popover, or the editor when there are no forwards (the
/// statusbar item is hidden then).
fn manage_forwards(
    forwards_view: &Entity<labonair_forwards_ui::ForwardsView>,
    cx: &mut Context<AppShell>,
) {
    if forwards_view.read(cx).rows().is_empty() {
        labonair_commands::dispatch_user(
            cx,
            labonair_forwards::palette::OPEN_EDITOR_COMMAND,
            serde_json::json!({"host": null}),
        );
    } else {
        forwards_view.update(cx, |v, cx| v.request_open(cx));
    }
}

pub(crate) fn bootstrap(
    theme: Entity<ThemeStore>,
    background: Entity<BackgroundStore>,
    notifications: Entity<NotificationCenter>,
    composition: AppComposition,
    tokio: TokioHandle,
    window: &mut Window,
    cx: &mut Context<AppShell>,
) -> AppShell {
    // User theme files: load, watch, and report skipped files.
    crate::theme_loader::load_and_watch(&theme, cx);
    crate::path_install::init(cx);
    crate::agent_skill::init(cx);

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
    // a background executor. The empty snapshot prevents the
    // constructor from opening a local default tab before that atomic claim.
    let session_snapshot = Some(labonair_workspace::session_v3::SpacesSnapshotV3::new(
        Vec::new(),
        0,
    ));
    // SSH / SFTP / transfers: the background session host's proxies; every
    // session lives in the host (ADR 0006, ADR 0007).
    let daemon = crate::session_host::daemon_services(&composition, cx);
    let ssh_service: Arc<dyn SshConnectionService> = Arc::new(daemon.clone());
    let ssh_remote_service: Arc<dyn SshRemoteCommandService> = Arc::new(daemon.clone());
    let ssh_remote_file_service: Arc<dyn SshRemoteFileService> = Arc::new(daemon.clone());
    let ssh_forward_service: Arc<dyn SshForwardService> = Arc::new(daemon.clone());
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
                HostManagerServices {
                    database: composition.db().clone(),
                    secrets: composition.secrets().clone(),
                    data_dir: labonair_filesystem::paths::data_dir(),
                    host_event_handler: Some(host_event_handler),
                    ssh_tester,
                    ssh_config: ssh_config.clone(),
                },
                tokio.clone(),
                theme.clone(),
                cx,
            )
        })
    };
    let sftp_session_service: Arc<dyn SftpSessionService> = Arc::new(daemon.clone());
    let sftp_browser_service: Arc<dyn SftpBrowserService> = Arc::new(daemon.clone());
    let transfer_service: Arc<dyn TransferService> = Arc::new(daemon.clone());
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
            WorkspaceRuntime {
                registry,
                automation_events: composition.automation_events().clone(),
                background: background_host,
                tokio: tokio.clone(),
                dirs: labonair_workspace::WorkspaceDirs::user(),
            },
            WorkspaceServices {
                daemon_services: daemon,
                ssh: ssh_service.clone(),
                ssh_remote: ssh_remote_service.clone(),
                ssh_remote_file: ssh_remote_file_service.clone(),
                ssh_forwards: ssh_forward_service.clone(),
                sftp_session: sftp_session_service.clone(),
                sftp_browser: sftp_browser_service.clone(),
                git: git_service.clone(),
                git_graph_service: git_graph_service.clone(),
                ssh_event_source,
                mcp_event_source,
                mcp_access: agent_access_service,
                mcp_tab_operations,
                transfer_service,
            },
            WorkspaceShared {
                theme: theme.clone(),
                agent_access: agent_access.clone(),
                host_view: {
                    // Workspace's continuous host-data needs (picker rows, tunnel
                    // status) still go through this narrow `HostView` contract;
                    // separately, `host_manager.clone()` below hands Workspace the
                    // concrete entity too, for rendering the `Hosts` tab body
                    let hm = host_manager.clone();
                    labonair_hosts_host::HostView {
                        host_ids: Rc::new({
                            let hm = hm.clone();
                            move |cx| hm.read(cx).host_ids()
                        }),
                        host_name: Rc::new({
                            let hm = hm.clone();
                            move |id, cx| hm.read(cx).host_name(id)
                        }),
                        route_labels: Rc::new({
                            let hm = hm.clone();
                            move |id, cx| hm.read(cx).route_labels(id)
                        }),
                        picker_rows: Rc::new({
                            let hm = hm.clone();
                            move |cx| hm.read(cx).picker_rows()
                        }),
                        recent_picker_rows: Rc::new({
                            let hm = hm.clone();
                            move |n, cx| hm.read(cx).recent_picker_rows(n)
                        }),
                        set_status: Rc::new({
                            let hm = hm.clone();
                            move |id, status, cx| {
                                hm.update(cx, |h, cx| h.set_status(id, status, cx));
                            }
                        }),
                        set_forward_states: Rc::new({
                            let hm = hm.clone();
                            move |states, cx| {
                                hm.update(cx, |h, cx| h.set_forward_states(states, cx));
                            }
                        }),
                        saved_forwards: Rc::new({
                            let hm = hm.clone();
                            move |host_id, cx| hm.read(cx).saved_forwards(host_id)
                        }),
                        save_forward: Rc::new(move |host_id, forward, cx| {
                            hm.update(cx, |h, cx| h.save_forward(host_id, forward, cx));
                        }),
                    }
                },
                hosts: host_manager.clone(),
            },
            session_snapshot,
            window,
            cx,
        )
    });
    workspace.update(cx, |workspace, cx| workspace.connect_session_server(cx));
    let forwards_view = cx.new(|_| labonair_forwards_ui::ForwardsView::new());
    // Workspace emits intent for cross-surface navigation it can't present
    // itself (the project-folder picker is a native OS dialog).
    cx.subscribe_in(&workspace, window, {
        let forwards_view = forwards_view.clone();
        move |this, _, event: &WorkspaceEvent, _window, cx| match event {
            WorkspaceEvent::OpenProject => open_project_picker(this.workspace.clone(), cx),
            WorkspaceEvent::NewProjectSpace => new_project_space_picker(this.workspace.clone(), cx),
            WorkspaceEvent::ToggleSearch => this.toggle_search_overlay(_window, cx),
            WorkspaceEvent::ToggleFileFinder => this.toggle_file_finder(_window, cx),
            WorkspaceEvent::OpenHosts => {
                labonair_settings_ui::open_settings_window(Some("hosts"), cx)
            }
            WorkspaceEvent::OpenSessionsSettings => {
                labonair_settings_ui::open_settings_window(Some("sessions-host"), cx)
            }
            WorkspaceEvent::OpenForwardEditor {
                host_id,
                quick,
                edit,
            } => {
                this.open_forward_editor(host_id.clone(), quick.clone(), edit.clone(), _window, cx)
            }
            WorkspaceEvent::ManageForwards => manage_forwards(&forwards_view, cx),
            WorkspaceEvent::OpenForwardPrompt(id) => {
                this.open_forward_prompt(id.clone(), _window, cx)
            }
            WorkspaceEvent::QuitConfirmed(kind) => {
                if *kind == QuitKind::StopAll {
                    finalize_quit(&this.workspace, _window, cx, false);
                    this.workspace
                        .update(cx, |w, cx| w.quit_and_stop_all_sessions(cx));
                } else {
                    finalize_quit(&this.workspace, _window, cx, true);
                    match kind {
                        QuitKind::Window => _window.remove_window(),
                        QuitKind::Restart => relaunch_and_quit(&this.panels.updater, cx),
                        _ => cx.quit(),
                    }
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

    // Prompt opening stays local to the forwards dialog flow; domain actions
    // in the statusbar item dispatch registered commands directly.
    cx.subscribe(&forwards_view, {
        let workspace = workspace.clone();
        move |_this, _view, event: &labonair_forwards_ui::ForwardPromptRequest, cx| {
            workspace
                .read(cx)
                .port_forwards()
                .update(cx, |f, cx| f.request_prompt(event.0.clone(), cx));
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
                let forwards = workspace.read(cx).port_forwards();
                let forwards = forwards.read(cx);
                labonair_forwards_ui::build_rows(forwards.snapshot(), |id| {
                    forwards.host_label(id, cx)
                })
            };
            forwards_view.update(cx, |view, cx| view.set_rows(rows, cx));
        }
    })
    .detach();

    let git_panel =
        cx.new(|cx| GitPanelView::new(git_service.clone(), tokio.clone(), theme.clone(), cx));
    // DiffView cursor → Source Control selection.
    cx.subscribe_in(&workspace, window, {
        let git_panel = git_panel.clone();
        move |_, _, event: &WorkspaceEvent, _window, cx| {
            if let WorkspaceEvent::DiffCursorFile(path) = event {
                git_panel.update(cx, |panel, cx| panel.reveal_path(path, cx));
            }
        }
    })
    .detach();
    let git_graph =
        cx.new(|cx| GitGraphView::new(git_graph_service, tokio.clone(), theme.clone(), cx));
    // The workspace renders the Git Graph as a `PaneKind::GitGraph` tab — share
    // this single entity so the app-shell keeps feeding it the active CWD.
    workspace.update(cx, |w, _cx| w.set_git_graph(git_graph.clone()));

    // The one settings -> theme bridge (ADR 0010): applies the persisted
    // state now and re-derives colour mode, typography, metrics and themes on
    // every `SettingsStore` change, whoever wrote it.
    labonair_theme_ui::install_settings_bridge(&theme, cx);
    cx.observe(&host_manager, |_, _, cx| cx.notify()).detach();
    cx.subscribe(
        &host_manager,
        move |this, _, event: &HostManagerEvent, cx| match event {
            HostManagerEvent::ForwardsSaved { host_id, forwards } => {
                this.workspace
                    .read(cx)
                    .port_forwards()
                    .update(cx, |f, cx| f.apply_saved(host_id, forwards, cx));
            }
        },
    )
    .detach();
    // Auto-updater. Create its owner entity before composing the
    // command registry so its command handler can be registered at startup.
    let updater = cx.new(|cx| UpdaterView::new(tokio.clone(), theme.clone(), cx));
    if GeneralSettings::try_get(cx)
        .map(|s| s.check_for_updates())
        .unwrap_or(true)
    {
        updater.update(cx, |u, cx| u.run_check(false, cx));
    }

    cx.subscribe_in(&updater, window, {
        let workspace = workspace.clone();
        move |this, _, _: &RestartRequested, window, cx| {
            if !quit_vetoed(&workspace, QuitKind::Restart, window, cx) {
                finalize_quit(&workspace, window, cx, true);
                relaunch_and_quit(&this.panels.updater, cx);
            }
        }
    })
    .detach();

    let command_palette = cx.new(|cx| CommandPalette::new(theme.clone(), workspace.clone(), cx));
    cx.subscribe_in(
        &command_palette,
        window,
        |this, _, event: &PaletteEvent, _, cx| {
            this.handle_palette_event(event.clone(), cx);
        },
    )
    .detach();

    // `keymap.json`: load + merge + bind, publish the display
    // global, then live-watch the file so an edit takes effect with no
    // restart. Must run after the theme/prefs wiring above so a startup
    // banner (if the shipped default asset somehow fails to parse) has a
    // notification center to post into.
    let shell = cx.entity();
    let (control_command_tx, control_command_rx) =
        tokio::sync::mpsc::channel::<ControlCommandRequest>(64);
    cx.set_global(ScriptCommandClient);
    crate::control_loop::serve(
        control_command_rx,
        crate::control_loop::shell_handler(window.window_handle()),
        cx,
    );
    let onboarding_shell = shell.clone();
    let onboarding_open: labonair_onboarding::command_provider::OpenHandler =
        Rc::new(move |window: &mut Window, app: &mut App| {
            onboarding_shell.update(app, |shell, cx| shell.open_onboarding(true, window, cx));
        });
    let palette_shell = shell.clone();
    let host_picker_shell = palette_shell.clone();
    let palette_toggle: labonair_command_palette::command_provider::ToggleHandler =
        Rc::new(move |window: &mut Window, app: &mut App| {
            palette_shell.update(app, |shell, cx| shell.toggle_command_palette(window, cx));
        });
    let open_page_shell = shell.clone();
    let palette_open_page: labonair_command_palette::command_provider::OpenPageHandler =
        Rc::new(move |page: &str, window: &mut Window, app: &mut App| {
            open_page_shell.update(app, |shell, cx| {
                shell.show_command_palette_page(page, window, cx)
            })
        });
    let clear_palette_history: labonair_command_palette::command_provider::ClearHistoryHandler = {
        let palette = command_palette.clone();
        Rc::new(move |_window: &mut Window, app: &mut App| {
            palette.update(app, |palette, cx| palette.clear_history(cx));
        })
    };
    let palette_handlers = labonair_command_palette::command_provider::PaletteHandlers {
        toggle: palette_toggle,
        open_page: palette_open_page,
        clear_history: clear_palette_history,
    };
    let host_picker: labonair_workspace::command_provider::HostPicker =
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
    crate::command_services::install(
        cx,
        crate::command_services::CommandInstall {
            main_window: window.window_handle(),
            database: composition.db().clone(),
            workspace: workspace.clone(),
            git_panel: git_panel.clone(),
            git_graph: git_graph.clone(),
            theme: theme.clone(),
            updater: updater.clone(),
            onboarding_open: onboarding_open.clone(),
            palette: palette_handlers,
            open_host_picker: host_picker.clone(),
            host_manager: host_manager.clone(),
            transfers: transfers.clone(),
        },
    );
    let mut preview_handlers = labonair_commands::PreviewHandlerRegistry::default();
    // Snippets no longer holds the workspace entity: it runs
    // snippets through this narrow execution-host contract wired to the
    // active Workspace.
    let snippet_exec_host = {
        let ws = workspace.clone();
        labonair_snippets_host::SnippetExecutionHost::new(
            {
                let ws = ws.clone();
                move |pane_id, command, cx| {
                    ws.update(cx, |w, cx| w.inject_into_terminal(pane_id, command, cx))
                }
            },
            {
                let ws = ws.clone();
                move |cwd, command, window, cx| {
                    ws.update(cx, |w, cx| w.run_snippet_local(cwd, command, window, cx))
                }
            },
            {
                let ws = ws.clone();
                move |host_id, command, window, cx| {
                    ws.update(cx, |w, cx| {
                        w.run_snippet_ssh_terminal(host_id, command, window, cx)
                    })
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
    crate::command_services::register_snippets_commands(cx, &snippets);

    labonair_theme_ui::command_provider::register_palette_preview_handlers(
        &mut preview_handlers,
        &theme,
    );
    cx.set_global(preview_handlers);

    // Explorer no longer holds the workspace entity: it opens files,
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
        .with_remote_session({
            let ws = ws.clone();
            move |host_id, cx| ws.read(cx).ssh_session_for_host(&host_id)
        })
        .with_follow(
            {
                let ws = ws.clone();
                move |cx| ws.read(cx).explorer_follows(cx)
            },
            move |cx| ws.update(cx, |w, cx| w.toggle_explorer_follow(cx)),
        )
    };
    let explorer = cx.new(|cx| {
        ExplorerView::new(theme.clone(), explorer_host, tokio.clone(), cx)
            .with_git(git_service.clone())
    });
    crate::command_services::register_explorer_commands(cx, &explorer);
    crate::keymap_loader::reload_and_apply(cx).detach_and_log_err(cx);
    crate::keymap_loader::watch(cx);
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
        let target = workspace.read(cx).explorer_root(cx);
        explorer.update(cx, |e, cx| e.set_root(target, cx));
    }
    cx.observe(&workspace, {
        let explorer = explorer.clone();
        move |_, workspace, cx| {
            let target = workspace.read(cx).explorer_root(cx);
            explorer.update(cx, |e, cx| {
                e.set_root(target, cx);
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
            let remote = workspace.read(cx).active_remote_target(cx);
            git_panel.update(cx, |g, cx| g.set_target(root.clone(), remote.clone(), cx));
            git_graph.update(cx, |g, cx| g.set_root(root, cx));
            git_graph.update(cx, |g, cx| g.set_remote_target(remote, cx));
        }
    })
    .detach();
    {
        let root = workspace.read(cx).git_root(cx);
        let remote = workspace.read(cx).active_remote_target(cx);
        git_panel.update(cx, |g, cx| g.set_target(root.clone(), remote.clone(), cx));
        git_graph.update(cx, |g, cx| g.set_root(root, cx));
        git_graph.update(cx, |g, cx| g.set_remote_target(remote, cx));
    }

    App::on_action(cx, {
        let workspace = workspace.clone();
        let handle = window.window_handle();
        move |_: &crate::menu::Quit, cx| {
            let workspace = workspace.clone();
            // The action is dispatched from inside the window's own update.
            cx.defer(move |cx| {
                let vetoed = handle.update(cx, |_, window, cx| {
                    let vetoed = quit_vetoed(&workspace, QuitKind::App, window, cx);
                    if vetoed {
                        window.activate_window();
                    }
                    vetoed
                });
                if !vetoed.unwrap_or(false) {
                    cx.quit();
                }
            });
        }
    });

    // Persist the final window geometry on close (the throttled per-render save
    // covers force-quit within the last second).
    window.on_window_should_close(cx, {
        let workspace = workspace.clone();
        move |window, cx| {
            // Vetoes the close and opens the confirmation dialog; its buttons
            // finish through `WorkspaceEvent::QuitConfirmed`.
            if quit_vetoed(&workspace, QuitKind::Window, window, cx) {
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

    // Build the three docks from the workspace-owned layout file.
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
        let control_composition = composition.clone();
        let control_tokio = tokio.clone();
        sync_control_server(&composition, &tokio, control_command_tx.clone(), cx);
        cx.observe_global::<labonair_settings::SettingsStore>(move |_, cx| {
            workspace_for_settings.update(cx, |w, cx| {
                w.sync_tabs_in_sidebar(cx);
                w.reapply_terminal_settings(cx);
                cx.notify();
            });
            sync_control_server(
                &control_composition,
                &control_tokio,
                control_command_tx.clone(),
                cx,
            );
        })
        .detach();
    }

    // Populate the status-bar item registry, then build the `StatusBar` view.
    register_builtin_status_items(
        &workspace,
        &theme,
        &StatusItemViews {
            notifications: notifications.clone(),
            updater: updater.clone(),
            agent_access: agent_access.clone(),
            transfers_view: transfers.clone(),
            forwards_view: forwards_view.clone(),
        },
        cx,
    );
    let status_bar = cx.new(|cx| StatusBar::new(workspace.clone(), theme.clone(), cx));
    let notification_toasts =
        labonair_notifications::toast_overlay_registration(&notifications, &theme, cx);

    let key_sequence_hints =
        cx.new(|cx| labonair_keymap_ui::hints::KeySequenceHints::new(theme.clone(), window, cx));

    let modal_layer = cx.new(|_| ModalLayer::new());
    let titlebar = cx.new(|cx| Titlebar::new(theme.clone(), workspace.clone(), cx));
    let drag_latch = std::rc::Rc::default();
    let chrome = labonair_workspace::window_corner::WindowChrome {
        menu: titlebar.clone().into(),
        drag_region: std::rc::Rc::new(move |element| {
            crate::window_drag::region(element, std::rc::Rc::clone(&drag_latch))
        }),
    };
    workspace.update(cx, |w, _| w.set_window_chrome(chrome));
    cx.subscribe_in(
        &titlebar,
        window,
        |this, _, event: &TitlebarEvent, window, cx| match event {
            TitlebarEvent::Settings => {
                labonair_settings_ui::open_settings_window(None, cx);
            }
            TitlebarEvent::Keymap => {
                labonair_settings_ui::open_settings_window(Some("keymap"), cx);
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
    // only queues the target; a foreground poll applies it (ADR 0004).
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
        ShellParts {
            theme,
            background,
            workspace,
            titlebar,
            panels,
            status_bar,
            notification_toasts,
            key_sequence_hints,
            modal_layer,
            onboarding,
        },
        cx,
    );
    shell.start_onboarding(window, cx);
    shell
}

fn relaunch_and_quit(updater: &Entity<UpdaterView>, cx: &mut App) {
    updater.update(cx, |updater, cx| updater.relaunch_on_quit(cx));
}

/// The one quit finalizer: persist the window geometry, commit the shared
/// Workspace lease (bounded) and flush queued settings writes. The stop-all
/// path releases the lease itself after stopping the host.
/// Ask the workspace whether `kind` needs its confirmation dialog first.
fn quit_vetoed(
    workspace: &Entity<Workspace>,
    kind: QuitKind,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let confirm = WorkspaceSettings::try_get(cx)
        .map(|s| s.confirm_quit_with_active_sessions())
        .unwrap_or(true);
    let tied_to_app = labonair_terminal_host::spawn::tied_to_app();
    workspace.update(cx, |w, cx| {
        w.request_quit(kind, confirm, tied_to_app, window, cx)
    })
}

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
        workspace.update(cx, |workspace, cx| workspace.close_session_server(cx));
    }
    flush_user_settings_writes();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn api_list_contains_exactly_the_seven_protocol_methods() {
        let (commands, _requests) = tokio::sync::mpsc::channel(1);
        let service = control_service(Default::default(), commands);
        let names: Vec<String> = service
            .call("api.list", serde_json::json!({}))
            .await
            .expect("api.list")
            .as_array()
            .expect("method list")
            .iter()
            .filter_map(|method| {
                method
                    .get("name")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned)
            })
            .collect();
        assert_eq!(
            names,
            [
                "api.list",
                "api.describe",
                "server.version",
                "events.subscribe",
                "command.list",
                "command.run",
                "terminal.wait",
            ]
        );
    }
}
