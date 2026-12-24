// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Terminal and SSH-terminal behavior of the [`Workspace`]: opening terminal tabs,
//! spawning and adopting sessions, building terminal views, respawning panes and
//! running snippets in them.

use crate::pane::PaneId;
use crate::ssh_connection::ConnectionState;
use crate::views::terminal::TerminalView;
use crate::{
    adopted_session_options, local_terminal_environment, report_session_host_unavailable,
    terminal_emulator_config, terminal_settings, AdoptedSession, PaneEntry, Workspace,
    WorkspaceDirs, SERVER_STOPPED_REASON,
};
use gpui::AppContext as _;
use gpui::{App, Context, Entity, Window};
use labonair_settings::{content::terminal::CursorStyle as PrefCursorStyle, TerminalSettings};
use labonair_terminal::TerminalColorsExt as _;
use labonair_terminal::{
    DaemonHost, SessionHandle, SessionId, SessionOptions, TermDimensions, TerminalColors,
};

impl Workspace {
    /// Open a new local terminal tab.
    pub(crate) fn new_terminal_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_terminal_tab(window, cx);
    }

    /// Open a new local terminal tab rooted at `cwd` — the Explorer's
    /// "Open in Terminal" context action.
    pub fn new_terminal_tab_in(
        &mut self,
        cwd: Option<String>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_publish_tab(cx) {
            return;
        }
        let Some(session) = self.spawn_session(cwd.clone(), None, cx) else {
            return;
        };
        self.publish_terminal_tab(session, cwd, cx);
    }

    pub fn inject_into_terminal(&self, pane_id: &str, text: &str, cx: &App) -> Result<(), String> {
        let (_, pane) = self
            .pane_with_public_id(pane_id, cx)
            .map_err(|error| error.message)?;
        let terminal = self
            .panes
            .terminal(pane)
            .ok_or_else(|| "the target pane is not a terminal".to_string())?;
        terminal
            .view
            .read(cx)
            .handle()
            .write(text.as_bytes())
            .map_err(|error| error.to_string())
    }

    /// The pane of a connected SSH terminal for `host_id`, if one is open.
    pub fn connected_ssh_terminal(&self, host_id: &str, cx: &App) -> Option<PaneId> {
        let store = self.ssh_ui.connect.read(cx).store();
        let store = store.read(cx);
        let active = self.active_pane(cx).map(|(_, pane)| pane);
        self.panes
            .ssh_links()
            .filter(|link| link.host_id == host_id)
            .filter(|link| {
                store
                    .get(&link.ssh_id)
                    .is_some_and(|entry| entry.state == ConnectionState::Connected)
            })
            .min_by_key(|link| Some(link.pane_id) != active)
            .map(|link| link.pane_id)
    }

    /// Make a shell on `host_id` sit in `dir`: focus a connected SSH terminal
    /// of that host and `cd` it, or open a new SSH tab that changes into `dir`
    /// once connected.
    pub fn open_ssh_terminal_in(
        &mut self,
        host_id: &str,
        dir: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if let Some(pane) = self.connected_ssh_terminal(host_id, cx) {
            if self.focus_pane_tab(pane, window, cx) {
                let quoted = labonair_util::shell::quote(dir);
                let terminal = self
                    .panes
                    .terminal(pane)
                    .ok_or_else(|| "the SSH terminal pane is gone".to_string())?;
                return terminal
                    .view
                    .read(cx)
                    .handle()
                    .write(format!("cd {quoted}\n").as_bytes())
                    .map_err(|error| error.to_string());
            }
        }
        let ssh_id = self
            .connect_host(host_id.to_string(), window, cx)
            .ok_or_else(|| "the SSH tab could not be opened".to_string())?;
        self.queue_remote_cd(&ssh_id, dir, cx);
        Ok(())
    }

    /// Change the shell of `ssh_id` into `dir` once it is connected.
    pub(crate) fn queue_remote_cd(&mut self, ssh_id: &str, dir: &str, cx: &mut Context<Self>) {
        let quoted = labonair_util::shell::quote(dir);
        self.ssh_ui.connect.update(cx, |c, _| {
            c.run_when_connected(ssh_id, format!("cd {quoted}"))
        });
    }

    /// Open a new local terminal tab in `cwd` and run `command` in it —
    /// snippet "terminal" mode, local target.
    pub fn run_snippet_local(
        &mut self,
        cwd: Option<String>,
        command: String,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        if !self.can_publish_tab(cx) {
            return None;
        }
        let session = self.spawn_session(cwd.clone(), None, cx)?;
        let _ = session
            .1
            .write(format!("{}\n", command.trim_end()).as_bytes());
        self.publish_terminal_tab(session, cwd, cx)
            .map(|tab| tab.to_string())
    }

    /// Open (or reuse a connection to) an SSH tab for `host_id` and run
    /// `command` in it once the session is established — snippet "terminal"
    /// mode, SSH target.
    pub fn run_snippet_ssh_terminal(
        &mut self,
        host_id: String,
        command: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        if let Some(ssh_id) = self.connect_host(host_id, window, cx) {
            self.ssh_ui
                .connect
                .update(cx, |c, _| c.run_when_connected(&ssh_id, command));
            Some(ssh_id)
        } else {
            None
        }
    }

    /// The `ssh_id` of a live SSH session for `host_id`, if one is open — used
    /// by snippet "silent" mode against SSH targets.
    pub fn ssh_session_for_host(&self, host_id: &str) -> Option<String> {
        self.panes
            .ssh_links()
            .find(|t| t.host_id == host_id)
            .map(|t| t.ssh_id.clone())
    }

    pub(crate) fn theme_colors(&self, cx: &App) -> TerminalColors {
        TerminalColors::from_theme(self.theme.read(cx).theme())
    }

    pub(crate) fn alloc_pane(&mut self) -> PaneId {
        crate::pane::next_id()
    }

    /// Spawn a local terminal session in `cwd` and return its id + handle +
    /// scrollback-file UUID. When `replay_scrollback_id` is `Some`, that id is
    /// reused (session restore) and its persisted scrollback — if any — is fed
    /// into the emulator before the shell starts; otherwise a fresh
    /// id is minted.
    pub(crate) fn spawn_session(
        &self,
        cwd: Option<String>,
        replay_scrollback_id: Option<&str>,
        cx: &mut App,
    ) -> Option<(SessionId, SessionHandle, String)> {
        self.spawn_session_with(cwd, replay_scrollback_id, None, None, cx)
    }

    /// [`Self::spawn_session`] that also types `startup_command` into the new
    /// shell (session-restore resume).
    pub(crate) fn spawn_session_with(
        &self,
        cwd: Option<String>,
        replay_scrollback_id: Option<&str>,
        startup_command: Option<String>,
        argv: Option<&[String]>,
        cx: &mut App,
    ) -> Option<(SessionId, SessionHandle, String)> {
        let ts = terminal_settings(cx);
        let shell = (!ts.shell().trim().is_empty()).then(|| ts.shell().to_string());
        let cursor_shape = Some(match ts.cursor_style() {
            PrefCursorStyle::Block => labonair_terminal::CursorShape::Block,
            PrefCursorStyle::Underline => labonair_terminal::CursorShape::Underline,
            PrefCursorStyle::Bar => labonair_terminal::CursorShape::Beam,
        });
        let scrollback_id = replay_scrollback_id
            .map(str::to_string)
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let replay_scrollback = replay_scrollback_id.and_then(|id| {
            labonair_terminal::scrollback::load(
                &WorkspaceDirs::data(cx),
                id,
                Some(ts.scrollback_max_bytes()),
            )
        });
        let options = SessionOptions {
            working_directory: cwd,
            shell,
            args: ts.shell_args(),
            env: local_terminal_environment(ts.environment_variables()),
            scrollback: Some(ts.scrollback().max(1) as usize),
            replay_scrollback,
            cursor_shape,
            cursor_blink: Some(ts.cursor_blink()),
            cursor_force_style: ts.cursor_force_style(),
            word_separators: Some(ts.word_separator().to_string()),
            startup_command,
            ..SessionOptions::default()
        };
        let mut options = options;
        if let Some(argv) = argv {
            // `env` executes the vector as is; naming it as the program also
            // keeps shell integration from appending shell flags.
            options.shell = Some("/usr/bin/env".to_string());
            options.args = argv.to_vec();
        }
        let session_id = match self.create_registry_session(&ts, &scrollback_id, options, cx) {
            Ok(id) => id,
            Err(err) => {
                tracing::error!(%err, "failed to spawn terminal session");
                return None;
            }
        };
        let handle = self.registry.handle(session_id)?;
        Some((session_id, handle, scrollback_id))
    }

    /// Create the registry session of a new pane in the host server, starting
    /// it when it is not running (ADR 0006, ADR 0007). The server is only asked
    /// on a worker thread; a failure ends the pane's session and is reported.
    fn create_registry_session(
        &self,
        ts: &TerminalSettings,
        scrollback_id: &str,
        options: SessionOptions,
        cx: &mut App,
    ) -> Result<SessionId, String> {
        let report = |err: String, cx: &mut App| {
            report_session_host_unavailable(
                "The terminal could not be started.",
                "terminal",
                err,
                cx,
            );
        };
        if self.session_server_down(cx) {
            let err = SERVER_STOPPED_REASON.to_string();
            report(err.clone(), cx);
            return Err(err);
        }
        let (host, outcome) =
            DaemonHost::deferred(&WorkspaceDirs::data(cx), ts.detached_scrollback_lines());
        let session = self.registry.create_with_host(
            &host.for_pane(scrollback_id),
            self.theme_colors(cx),
            TermDimensions::new(80, 24),
            options,
        );
        match &session {
            Err(err) => report(err.clone(), cx),
            Ok(_) => cx
                .spawn(async move |cx| {
                    if let Ok(Err(err)) = outcome.await {
                        cx.update(|cx| report(err, cx)).ok();
                    }
                })
                .detach(),
        }
        session
    }

    /// Attach the daemon session `host_session_id` (session restore, recovered
    /// sessions) instead of spawning a shell. `scrollback_id` keys the pane's
    /// persisted scrollback. The attach runs on a worker thread; the receiver
    /// yields its outcome.
    pub(crate) fn adopt_hosted_session(
        &self,
        host_session_id: u64,
        scrollback_id: String,
        cx: &mut App,
    ) -> Result<AdoptedSession, String> {
        let ts = terminal_settings(cx);
        let (host, attached) =
            DaemonHost::deferred(&WorkspaceDirs::data(cx), ts.detached_scrollback_lines());
        let host = host
            .for_pane(scrollback_id.clone())
            .adopting(host_session_id);
        let session_id = self.registry.create_with_host(
            &host,
            self.theme_colors(cx),
            TermDimensions::new(80, 24),
            adopted_session_options(terminal_emulator_config(cx), ts.detached_scrollback_lines()),
        )?;
        let handle = self
            .registry
            .handle(session_id)
            .ok_or_else(|| "session vanished".to_string())?;
        Ok(AdoptedSession {
            session_id,
            handle,
            scrollback_id,
            attached,
        })
    }

    pub(crate) fn new_terminal_view(
        &mut self,
        handle: SessionHandle,
        tab_id: u64,
        pane_id: PaneId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TerminalView> {
        let theme = self.theme.clone();
        let background = self.background.clone();
        let identity = self.automation_identity(pane_id, tab_id, cx);
        let automation_events = self.automation_events.clone();
        let view = cx.new(|cx| {
            TerminalView::new(
                handle,
                theme,
                background,
                automation_events,
                identity,
                window,
                cx,
            )
        });
        cx.observe(&view, |this, _, cx| this.save_session_lazily(cx))
            .detach();
        cx.subscribe_in(
            &view,
            window,
            |this, view, ev: &crate::views::terminal::HostedMenuAction, window, cx| {
                let pane = this
                    .panes
                    .terminals()
                    .find(|(_, e)| e.view == *view)
                    .map(|(p, _)| p);
                if let Some(pane) = pane {
                    this.run_hosted_action(pane, ev.0, window, cx);
                }
            },
        )
        .detach();
        cx.subscribe_in(
            &view,
            window,
            |this, view, ev: &crate::views::terminal::ProgramNotification, _, cx| {
                let pane = this
                    .panes
                    .terminals()
                    .find(|(_, e)| e.view == *view)
                    .map(|(p, _)| p);
                if let Some(pane) = pane {
                    this.publish_program_notification(pane, &ev.0, cx);
                }
            },
        )
        .detach();
        view
    }

    pub(crate) fn automation_identity(
        &mut self,
        pane_id: PaneId,
        tab_id: u64,
        cx: &Context<Self>,
    ) -> labonair_automation_core::EventIdentity {
        let (space, tab) = {
            let tabs = self.tabs.read(cx);
            let spaces = self.spaces.read(cx);
            let tab = tabs.get(tab_id);
            (
                tab.and_then(|tab| spaces.get(tab.space_id).map(|space| space.shared_id)),
                tab.map(|tab| tab.shared_id),
            )
        };
        let pane = self.public_pane_id(pane_id);
        labonair_automation_core::EventIdentity {
            space: space.map(|id| format!("space:{}", id.as_uuid())),
            tab: tab.map(|id| format!("tab:{}", id.as_uuid())),
            pane: Some(pane),
        }
    }

    /// Spawn a new local terminal session and add a workspace tab for it.
    pub(crate) fn open_terminal_tab(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_publish_tab(cx) {
            return;
        }
        let cwd = self.terminal_spawn_cwd(cx);
        self.start_terminal_tab(cwd, cx);
    }

    /// Start a local shell in `cwd` and add its tab through the server.
    /// `None` when the shell could not start; the tab appears with the push.
    pub(crate) fn start_terminal_tab(
        &mut self,
        cwd: Option<String>,
        cx: &mut Context<Self>,
    ) -> Option<labonair_workspace_storage::TabId> {
        let session = self.spawn_session(cwd.clone(), None, cx)?;
        self.publish_terminal_tab(session, cwd, cx)
    }

    /// Replace the session of terminal pane `pane_id`: SSH reconnects, a local
    /// pane gets a new shell in its own cwd (else the tab's).
    pub(crate) fn respawn_terminal_pane(
        &mut self,
        tab_id: u64,
        pane_id: PaneId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(entry) = self.panes.terminal(pane_id) else {
            return;
        };
        let (old_session, pane_cwd) = (entry.session_id, entry.view.read(cx).cwd());
        let old_scrollback = entry.scrollback_id.clone();
        if self.panes.ssh(pane_id).is_some() {
            self.reconnect_ssh_pane(pane_id, window, cx);
            return;
        }
        let cwd = pane_cwd.or_else(|| {
            self.tabs
                .read(cx)
                .get(tab_id)
                .and_then(|t| t.data.cwd.clone())
        });
        let Some((session_id, handle, scrollback_id)) =
            self.spawn_session(cwd.clone(), Some(&old_scrollback), cx)
        else {
            return;
        };
        self.registry.close(old_session);
        let view = self.new_terminal_view(handle, tab_id, pane_id, window, cx);
        self.panes.set_terminal(
            pane_id,
            PaneEntry {
                session_id,
                view,
                scrollback_id,
            },
        );
        self.tabs.update(cx, |s, cx| {
            if s.get(tab_id)
                .is_some_and(|t| t.data.session_id == Some(old_session))
            {
                s.set_session(tab_id, session_id, cwd, cx);
            }
        });
        self.focus_active(window, cx);
        self.save_session_soon(cx);
        cx.notify();
    }

    /// Re-apply the live-tunable terminal settings (scrollback depth, cursor
    /// shape/blink, word separators) to every open terminal pane, and repaint
    /// them so a `terminalOpacity` / `terminalCursorBlinkInterval` change is
    /// visible immediately. Called from the shell's `SettingsStore` observer.
    pub fn reapply_terminal_settings(&mut self, cx: &mut Context<Self>) {
        let cfg = terminal_emulator_config(cx);
        let views: Vec<Entity<TerminalView>> = self
            .panes
            .terminals()
            .map(|(_, e)| e)
            .map(|e| e.view.clone())
            .collect();
        for view in views {
            let handle = view.read(cx).handle().clone();
            let _ = handle.with(|s| s.apply_runtime_config(cfg.clone()));
            view.update(cx, |_, cx| cx.notify());
        }
    }
}
