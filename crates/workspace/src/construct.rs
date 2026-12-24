// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Construction of a [`Workspace`]: the store observers, background sync
//! tasks, SSH-facing entities and name inputs it is wired from, and the
//! startup restore pass.

use crate::editor_git_bridge::WorkspaceGitBridge;
use crate::editor_services::EditorServices;
use crate::pane_record::Panes;
use crate::port_forwards::PortForwards;
use crate::project_search::ProjectSearch;
use crate::remote_edits::{RemoteEditEvent, RemoteEdits};
use crate::spaces::{SpaceStore, DEFAULT_SPACE_ID};
use crate::ssh_connect::SshConnect;
use crate::ssh_event_bridge::SshEventBridge;
use crate::tabs::TabStore;
use crate::theme::ThemeStore;
use crate::workspace_events::WorkspaceEvent;
use crate::{
    agent_integration, context, forward_notify, program_notifications, project_trust,
    recent_projects, PendingOpen, Workspace, WorkspaceRuntime, WorkspaceServices, WorkspaceShared,
    AGENT_SYNC_INTERVAL, META_SYNC_INTERVAL,
};
use gpui::AppContext as _;
use gpui::{Context, Entity, Subscription, Task, Window};
use labonair_background_host::BackgroundHost;
use labonair_editor::{LanguageServers, LanguageServiceRuntime};
use labonair_git::GitService;
use labonair_hosts_host::HostView;
use labonair_settings::{content::general::StartupTab, GeneralSettings, Settings as _};
use labonair_ssh::{SshConnectionService, SshForwardService, SshRemoteFileService};
use labonair_ui_kit::{InputEvent, InputState};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use tokio::runtime::Handle as TokioHandle;

struct SshSurfaces {
    ssh_connect: Entity<SshConnect>,
    remote_edits: Entity<RemoteEdits>,
    port_forwards: Entity<PortForwards>,
}

struct NameInputs {
    rename_input: Entity<InputState>,
    new_space_search: Entity<InputState>,
    subscriptions: [Subscription; 2],
}

impl Workspace {
    pub fn new(
        runtime: WorkspaceRuntime,
        services: WorkspaceServices,
        shared: WorkspaceShared,
        restore: Option<crate::session_v3::SpacesSnapshotV3>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let WorkspaceRuntime {
            registry,
            automation_events,
            background,
            tokio,
            dirs,
        } = runtime;
        let data_dir = dirs.data.clone();
        cx.set_global(dirs);
        let WorkspaceServices {
            ssh,
            ssh_remote,
            ssh_remote_file,
            ssh_forwards,
            sftp_session,
            sftp_browser,
            git,
            git_graph_service,
            ssh_event_source,
            transfers,
            daemon_services,
        } = services;
        let WorkspaceShared {
            theme,
            host_view,
            hosts,
        } = shared;
        let tabs = cx.new(|_| TabStore::new());
        let spaces = cx.new(|_| SpaceStore::new());
        let server_workspace =
            cx.new(|_| crate::server_workspace::ServerWorkspace::new(data_dir.clone()));
        Self::observe_stores(&tabs, &spaces, &server_workspace, &theme, &background, cx);
        let (meta_sync, agent_sync) = Self::spawn_sync_tasks(cx);

        let ssh_event_bridge = {
            let workspace = cx.entity().downgrade();
            cx.new(|cx| SshEventBridge::new(ssh_event_source, workspace, cx))
        };
        let search_tokio = tokio.clone();
        let SshSurfaces {
            ssh_connect,
            remote_edits,
            port_forwards,
        } = Self::build_ssh_surfaces(
            &ssh,
            ssh_remote_file,
            ssh_forwards,
            &tokio,
            &theme,
            &host_view,
            cx,
        );
        let NameInputs {
            rename_input,
            new_space_search,
            subscriptions: _input_subs,
        } = Self::build_name_inputs(window, cx);
        let editor_services = Self::build_editor_services(&git, &tokio, &data_dir);
        let mut this = Self {
            daemon_services,
            registry,
            automation_events,
            tabs,
            spaces,
            server_workspace,
            shared: crate::shared_state::SharedState::default(),
            closing: crate::closing::Closing::default(),
            attaching_sessions: Default::default(),
            spaces_ui: crate::spaces_state::SpacesUi::new(
                recent_projects::load(&data_dir),
                new_space_search,
                cx.focus_handle(),
                cx.focus_handle(),
            ),
            theme,
            background,
            layouts: HashMap::new(),
            panes: Panes::default(),
            agent_attention: crate::agent_attention::AgentAttention::new(agent_sync),
            editors: HashMap::new(),
            sticky_roots: Default::default(),
            pane_ui: Default::default(),
            git_graph: None,
            onboarding: None,
            hosts,
            project_diff: crate::project_diff_state::ProjectDiffState::default(),
            ssh_ui: crate::ssh_ui::SshUi {
                connect: ssh_connect,
                port_forwards,
                prompt_shown: false,
                _event_bridge: ssh_event_bridge,
            },
            project_search: ProjectSearch::new(search_tokio),
            status_items: crate::status_items_state::StatusItems::new(),
            context: context::WorkspaceContext::standalone(),
            docks: crate::docks::Docks::new(),
            frame: Default::default(),
            pane_registry: Default::default(),
            remote_edits,
            pending_open: Vec::new(),
            pending_host_confirmation: None,
            tab_strip: Default::default(),
            rename_input,
            _input_subs,
            focus_handle: cx.focus_handle(),
            preview_url_cache: None,
            _meta_sync: meta_sync,
            resume: Default::default(),
            git,
            editor_services,
            project_trust: project_trust::ProjectTrust::new(cx),
            git_graph_service,
            remote_services: crate::remote_services::RemoteServices {
                ssh,
                ssh_remote,
                sftp_session,
                sftp_browser,
            },
            tokio,
            host_view,
            transfers,
            last_project_settings_rejection_signature: None,
        };
        this.flush_on_app_quit(cx);
        this.restore_or_seed(restore, window, cx);
        this.cleanup_scrollback(cx);
        this.save_session_soon(cx);
        this.handle_notification_actions(window, cx);
        this.ssh_ui.port_forwards.read(cx).sync_policy(cx);
        this
    }

    fn observe_stores(
        tabs: &Entity<TabStore>,
        spaces: &Entity<SpaceStore>,
        server_workspace: &Entity<crate::server_workspace::ServerWorkspace>,
        theme: &Entity<ThemeStore>,
        background: &BackgroundHost,
        cx: &mut Context<Self>,
    ) {
        cx.observe(tabs, |this, _, cx| {
            this.save_session_soon(cx);
            cx.notify()
        })
        .detach();
        cx.observe(spaces, |this, _, cx| {
            this.sync_project_trust(cx);
            this.save_session_soon(cx);
            cx.notify()
        })
        .detach();
        cx.subscribe(
            server_workspace,
            |this, _, event: &crate::server_workspace::ServerWorkspaceEvent, cx| {
                this.on_server_event(event, cx)
            },
        )
        .detach();
        if cx.has_global::<labonair_settings::SettingsStore>() {
            cx.observe_global::<labonair_settings::SettingsStore>(|this, cx| {
                this.ssh_ui.port_forwards.read(cx).sync_policy(cx);
                cx.notify()
            })
            .detach();
        }
        cx.subscribe(tabs, |this, _, ev: &crate::tabs::ActiveTabChanged, cx| {
            this.acknowledge_agent_badges(ev.0, cx);
            if let Some(editor) = this.editors.get(&this.editor_slot_for_tab(ev.0)).cloned() {
                editor.update(cx, |e, cx| e.check_external(cx));
            }
            let active_space = this.spaces.read(cx).active_id();
            let active_tab = this
                .tabs
                .read(cx)
                .get(ev.0)
                .filter(|tab| tab.space_id == active_space)
                .map(|tab| tab.id);
            this.spaces.update(cx, |s, _| {
                s.record_last_active_tab(active_space, active_tab);
            });
        })
        .detach();
        cx.observe(theme, |_, _, cx| cx.notify()).detach();
        cx.observe(background.pulse(), |_, _, cx| cx.notify())
            .detach();
    }

    fn spawn_sync_tasks(cx: &mut Context<Self>) -> (Task<()>, Task<()>) {
        let meta_sync = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(META_SYNC_INTERVAL).await;
            if this.update(cx, |this, cx| this.sync_meta(cx)).is_err() {
                break;
            }
        });
        let agent_sync = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(AGENT_SYNC_INTERVAL).await;
            if this.update(cx, |this, cx| this.sync_agents(cx)).is_err() {
                break;
            }
        });
        (meta_sync, agent_sync)
    }

    fn build_ssh_surfaces(
        ssh: &Arc<dyn SshConnectionService>,
        ssh_remote_file: Arc<dyn SshRemoteFileService>,
        ssh_forwards: Arc<dyn SshForwardService>,
        tokio: &TokioHandle,
        theme: &Entity<ThemeStore>,
        host_view: &HostView,
        cx: &mut Context<Self>,
    ) -> SshSurfaces {
        let ssh_connect =
            cx.new(|cx| SshConnect::new(ssh.clone(), tokio.clone(), theme.clone(), cx));
        cx.observe(&ssh_connect, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&ssh_connect, |this, _, event, cx| {
            this.on_ssh_connect_event(event, cx)
        })
        .detach();
        let remote_edits = cx.new(|cx| RemoteEdits::new(ssh_remote_file, tokio.clone(), cx));
        cx.subscribe(&remote_edits, |this, _, event, cx| match event {
            RemoteEditEvent::Staged {
                session_id,
                remote_path,
                host_id,
                temp_path,
                opened,
            } => {
                this.pending_open.push(PendingOpen::RemoteEdit {
                    session_id: session_id.clone(),
                    remote_path: remote_path.clone(),
                    host_id: host_id.clone(),
                    temp_path: temp_path.clone(),
                    opened: opened.clone(),
                });
                cx.notify();
            }
            RemoteEditEvent::Accepted { slot } => this.refresh_unsaved_markers(*slot, cx),
        })
        .detach();
        let port_forwards =
            cx.new(|cx| PortForwards::new(ssh_forwards, tokio.clone(), host_view.clone(), cx));
        cx.observe(&port_forwards, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&port_forwards, |this, _, event, cx| {
            this.on_port_forwards_event(event, cx)
        })
        .detach();
        SshSurfaces {
            ssh_connect,
            remote_edits,
            port_forwards,
        }
    }

    fn build_name_inputs(window: &mut Window, cx: &mut Context<Self>) -> NameInputs {
        let rename_input = cx.new(|cx| InputState::new(window, cx));
        let new_space_search =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search projects\u{2026}"));
        let subscriptions = [
            cx.subscribe(&rename_input, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    this.commit_tab_rename(cx);
                    this.commit_space_rename(cx);
                }
            }),
            cx.subscribe(
                &new_space_search,
                |this, _, event: &InputEvent, cx| match event {
                    InputEvent::Change => cx.notify(),
                    InputEvent::PressEnter { .. } => this.open_first_recent_match(cx),
                    _ => {}
                },
            ),
        ];
        NameInputs {
            rename_input,
            new_space_search,
            subscriptions,
        }
    }

    fn build_editor_services(
        git: &Arc<dyn GitService>,
        tokio: &TokioHandle,
        data_dir: &Path,
    ) -> EditorServices {
        let git_bridge = Arc::new(WorkspaceGitBridge::new(git.clone(), tokio.clone()));
        let language_services = Arc::new(LanguageServiceRuntime::default());
        language_services.set_tokio_handle(tokio.clone());
        let language_servers =
            LanguageServers::system(tokio.clone(), data_dir.join("trusted_projects.json"));
        EditorServices {
            git_bridge,
            language_services,
            language_servers,
            diagnostics: HashMap::new(),
        }
    }

    fn flush_on_app_quit(&self, cx: &mut Context<Self>) {
        cx.on_app_quit(|this, cx| {
            this.docks.flush(cx);
            let servers = this.editor_services.language_servers.shutdown_all();
            async move {
                let _ = servers.await;
            }
        })
        .detach();
    }

    /// A passed-in snapshot means session restore is on and a snapshot was
    /// found: every space it carried is replayed, even one that restores zero
    /// tabs. Without a snapshot the `startup_tab` preference seeds the single
    /// Default space. Orphaned daemon sessions are opened later by
    /// `apply_shared_bootstrap`, once the async restore has adopted its panes.
    fn restore_or_seed(
        &mut self,
        restore: Option<crate::session_v3::SpacesSnapshotV3>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(snapshot) = restore else {
            let startup = GeneralSettings::try_get(cx)
                .map(|s| s.default_startup_tab())
                .unwrap_or_default();
            match startup {
                StartupTab::Terminal => self.open_terminal_tab(window, cx),
                StartupTab::Empty => {}
            }
            return;
        };
        let mut space_ids = Vec::with_capacity(snapshot.spaces.len());
        for (index, entry) in snapshot.spaces.iter().enumerate() {
            let id = self.spaces.update(cx, |s, cx| {
                s.restore_entry(
                    index == 0,
                    labonair_workspace_storage::SpaceId::new(),
                    entry.name.clone(),
                    entry.session.identity.clone(),
                    cx,
                )
            });
            space_ids.push(id);
            self.tabs.update(cx, |s, _| s.set_current_space(id));

            let result = self.restore_session(&entry.session, window, cx);
            for (title, reason) in &result.failed {
                tracing::warn!(title, reason, "session tab not restored");
            }

            // `current_space` is still pinned to this space, so its resume tab
            // is read before the next space's restore overwrites
            // `TabStore::active_id`.
            let last_tab = self.tabs.read(cx).active_id();
            let belongs = self.tabs.read(cx).get(last_tab).map(|t| t.space_id) == Some(id);
            self.spaces.update(cx, |s, _| {
                s.record_last_active_tab(id, belongs.then_some(last_tab));
            });
        }

        let active_space_id = space_ids
            .get(snapshot.active_space_index)
            .copied()
            .unwrap_or(DEFAULT_SPACE_ID);
        self.apply_space_switch(active_space_id, cx);
    }

    fn handle_notification_actions(&self, window: &mut Window, cx: &mut Context<Self>) {
        cx.subscribe_in(
            &labonair_notifications::notification_center(cx),
            window,
            |this, _, event: &labonair_notifications::NotificationActionEvent, window, cx| {
                if event.action_id == forward_notify::SHOW_ACTION {
                    cx.emit(WorkspaceEvent::ManageForwards);
                } else if event.action_id == "workspace.open-script-error-file" {
                    let path = labonair_notifications::notification_center(cx)
                        .read(cx)
                        .snapshots()
                        .into_iter()
                        .find(|notification| notification.id == event.notification_id)
                        .and_then(|notification| notification.details)
                        .map(|path| path.to_string());
                    if let Some(path) = path {
                        this.open_file(path, false, window, cx);
                    }
                } else if let Some(id) = event
                    .action_id
                    .strip_prefix(forward_notify::AUTH_ACTION_PREFIX)
                {
                    cx.emit(WorkspaceEvent::OpenForwardPrompt(labonair_ssh::ForwardId(
                        id.to_string(),
                    )));
                } else if event.action_id == agent_integration::SHOW_AGENT_ACTION
                    || event.action_id == program_notifications::SHOW_PANE_ACTION
                {
                    this.open_agent_result(event.notification_id, window, cx);
                }
            },
        )
        .detach();
    }
}
