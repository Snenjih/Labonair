// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Terminal pane adapter: a local shell or an SSH shell.

use crate::command_args::{PaneLaunch, Program};
use gpui::{AnyElement, App, Context, IntoElement, SharedString, Styled, Window};

use super::{PaneSpec, SplitCloneError};
use crate::pane::PaneId;
use crate::{PaneEntry, Workspace};

impl Workspace {
    pub(crate) fn terminal_pane_spec(&self, pane: PaneId, cx: &App, spec: &mut PaneSpec) {
        let Some(entry) = self.panes.terminal(pane) else {
            return;
        };
        let (cwd, process) = entry.view.read(cx).shell_meta();
        // Clear program name wins over the raw shell/OSC title and the cwd name.
        let clear_name = self
            .panes
            .record(pane)
            .and_then(|r| r.agent.as_ref().map(|a| a.agent.label()).or(r.program_name));
        if let Some(name) = clear_name {
            spec.title = SharedString::from(name);
        } else if let Some(ssh) = self.panes.ssh(pane) {
            let host = self
                .host_view
                .host_name(&ssh.host_id, cx)
                .unwrap_or_else(|| ssh.host_id.clone());
            spec.title = SharedString::from(process.filter(|t| !t.is_empty()).unwrap_or(host));
        } else {
            spec.title = SharedString::from(
                process
                    .filter(|t| !t.is_empty())
                    .or_else(|| {
                        cwd.as_deref().map(|c| {
                            c.rsplit('/')
                                .find(|s| !s.is_empty())
                                .unwrap_or("/")
                                .to_string()
                        })
                    })
                    .unwrap_or_else(|| "Terminal".to_string()),
            );
        }
        spec.trailing = cwd.map(SharedString::from);
    }

    /// The terminal view, or the SSH loading screen while its connection is
    /// still being established (per pane, so a split next to a connecting
    /// pane keeps working).
    pub(super) fn terminal_pane_body(
        &mut self,
        pane: PaneId,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(entry) = self.panes.terminal(pane) else {
            return gpui::div().size_full().into_any_element();
        };
        let view = entry.view.clone();
        let blocking = self
            .panes
            .ssh(pane)
            .map(|t| t.ssh_id.clone())
            .and_then(|ssh_id| {
                self.ssh_store(cx)
                    .read(cx)
                    .get(&ssh_id)
                    .filter(|e| e.state.is_blocking())
                    .cloned()
            });
        match blocking {
            Some(connection) => self
                .ssh_ui
                .connect
                .update(cx, |c, cx| c.screen(connection, cx)),
            None => view.into_any_element(),
        }
    }

    /// New shell in the same cwd. An SSH pane opens a new connection to the
    /// same host: the SSH service has no channel multiplexing, so a host that
    /// needs a typed password asks for it again.
    pub(super) fn clone_terminal_pane(
        &mut self,
        source: PaneId,
        new_id: PaneId,
        launch: Option<&PaneLaunch>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), SplitCloneError> {
        let tab_id = self.tab_of_pane(source).ok_or_else(|| {
            SplitCloneError::Failed("The source terminal is no longer in a tab.".to_string())
        })?;
        let program = launch.and_then(|l| l.program.as_ref());
        let ssh_host = self.panes.ssh(source).map(|t| t.host_id.clone());
        if let Some(host_id) = ssh_host {
            let (ssh_id, session_id, feed, handle) =
                self.new_ssh_session(&host_id, cx).ok_or_else(|| {
                    SplitCloneError::Failed(
                        "The SSH session for the new pane could not be created.".to_string(),
                    )
                })?;
            if let Some(Program::Input(input)) = program {
                self.ssh_ui
                    .connect
                    .update(cx, |c, _| c.type_when_connected(&ssh_id, input.clone()));
            }
            self.attach_ssh_terminal(
                crate::SshPaneSession {
                    host_id,
                    ssh_id,
                    session_id,
                    feed,
                    handle,
                },
                new_id,
                tab_id,
                window,
                cx,
            );
            return Ok(());
        }
        let cwd = launch
            .and_then(|l| l.cwd.clone())
            .or_else(|| {
                self.panes
                    .terminal(source)
                    .and_then(|entry| entry.view.read(cx).cwd())
            })
            .or_else(|| self.terminal_spawn_cwd(cx));
        let argv = match program {
            Some(Program::Argv(argv)) => Some(argv.as_slice()),
            _ => None,
        };
        let (session_id, handle, scrollback_id) = self
            .spawn_session_with(cwd, None, None, argv, cx)
            .ok_or_else(|| {
                SplitCloneError::Failed("The shell could not be started.".to_string())
            })?;
        if let Some(Program::Input(input)) = program {
            let _ = handle.write(input.as_bytes());
        }
        let view = self.new_terminal_view(handle, tab_id, new_id, window, cx);
        self.panes.set_terminal(
            new_id,
            PaneEntry {
                session_id,
                view,
                scrollback_id,
            },
        );
        self.save_session_soon(cx);
        Ok(())
    }

    /// Close the session of a removed terminal pane and drop its connection.
    pub(super) fn retire_terminal_pane(
        &mut self,
        terminal: Option<PaneEntry>,
        ssh: Option<crate::SshTab>,
        cx: &mut Context<Self>,
    ) {
        if let Some(entry) = terminal {
            self.registry.close(entry.session_id);
        }
        if let Some(link) = ssh {
            self.release_ssh_link(link, cx);
        }
    }
}
