// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Workspace side of the detached session host (ADR 0009) outside of pane
//! creation and restore: recovered ("orphaned") sessions and quitting with
//! every session stopped.

use gpui::{App, Context, Window};
use labonair_notifications::{notification_center, Notification};
use labonair_settings::content::terminal::SessionHostMode;
use labonair_terminal::{BackgroundSession, HostControl};
use std::time::Duration;

use crate::host_restore;
use crate::pane::WorkspaceLayout;
use crate::pane_kind::PaneKind;
use crate::{terminal_settings, PaneEntry, Workspace};

/// The control contract of the background host (ADR 0025): async, never
/// blocks the UI thread, every call has a hard timeout.
pub(crate) fn host_control(cx: &App) -> HostControl {
    HostControl::new(
        labonair_filesystem::paths::data_dir(),
        terminal_settings(cx).detached_scrollback_lines(),
    )
}

impl Workspace {
    /// Pair each background session with the tab of this window that shows it
    /// (`See / Manage Terminals`).
    pub fn background_terminal_rows(
        &self,
        sessions: &[BackgroundSession],
        cx: &App,
    ) -> Vec<(BackgroundSession, Option<u64>)> {
        sessions
            .iter()
            .map(|session| {
                let tab = self
                    .panes
                    .iter()
                    .find(|(_, entry)| {
                        entry.view.read(cx).handle().host_session_id() == Some(session.id)
                    })
                    .and_then(|(pane, _)| self.tab_of_pane(*pane));
                (session.clone(), tab)
            })
            .collect()
    }

    /// Attach background session `id` as a new tab.
    pub fn open_background_terminal(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let control = host_control(cx);
        cx.spawn_in(window, async move |this, cx| {
            let session = control
                .list()
                .await
                .ok()
                .and_then(|sessions| sessions.into_iter().find(|s| s.id == id));
            this.update_in(cx, |this, window, cx| match session {
                Some(session) => this.open_adopted_tab(&session, window, cx),
                None => notification_center(cx).update(cx, |center, cx| {
                    center.push(
                        Notification::info("Terminal is gone", "It ended in the background host.")
                            .source("terminal")
                            .dedupe_key("terminal:background-terminal-gone")
                            .toast_for(Duration::from_secs(8)),
                        cx,
                    );
                }),
            })
            .ok();
        })
        .detach();
    }

    /// Close background session `id`: through its pane when this window shows
    /// it (the pane ends with it), else directly in the host.
    pub fn kill_background_terminal(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pane = self
            .panes
            .iter()
            .find(|(_, entry)| entry.view.read(cx).handle().host_session_id() == Some(id))
            .map(|(pane, entry)| (*pane, entry.session_id));
        match pane {
            Some((pane, session_id)) => {
                self.registry.kill(session_id);
                self.close_pane_id(pane, window, cx);
            }
            None => {
                let control = host_control(cx);
                cx.spawn(async move |_this, _cx| {
                    if let Err(error) = control.kill(id).await {
                        tracing::warn!(%error, "could not end the background session");
                    }
                })
                .detach();
            }
        }
    }

    /// Of the host's `alive` sessions, those no open pane holds: what a crash
    /// or a closed window left behind.
    fn recoverable_sessions(
        &self,
        alive: &[BackgroundSession],
        cx: &App,
    ) -> Vec<BackgroundSession> {
        let adopted: Vec<u64> = self
            .panes
            .values()
            .filter_map(|entry| entry.view.read(cx).handle().host_session_id())
            .collect();
        host_restore::orphans(alive, &adopted)
            .into_iter()
            .cloned()
            .collect()
    }

    /// Startup: open every unclaimed background session as a tab, no prompt.
    pub(crate) fn open_background_sessions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let control = host_control(cx);
        cx.spawn_in(window, async move |this, cx| {
            let alive = control.list().await.unwrap_or_default();
            this.update_in(cx, |this, window, cx| {
                for session in this.recoverable_sessions(&alive, cx) {
                    this.open_adopted_tab(&session, window, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// `Terminal: Recover Background Sessions`: open every unclaimed session
    /// as a new tab.
    pub fn recover_background_sessions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let control = host_control(cx);
        cx.spawn_in(window, async move |this, cx| {
            let alive = control.list().await.unwrap_or_default();
            this.update_in(cx, |this, window, cx| {
                let found = this.recoverable_sessions(&alive, cx);
                if found.is_empty() {
                    notification_center(cx).update(cx, |center, cx| {
                        center.push(
                            Notification::info("No background sessions", "Nothing to recover.")
                                .source("terminal")
                                .dedupe_key("terminal:no-background-sessions"),
                            cx,
                        );
                    });
                    return;
                }
                for session in found {
                    this.open_adopted_tab(&session, window, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn open_adopted_tab(
        &mut self,
        session: &BackgroundSession,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let scrollback_id = session
            .pane_tag
            .clone()
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let adopted = match self.adopt_hosted_session(session.id, scrollback_id, cx) {
            Ok(adopted) => adopted,
            Err(err) => {
                notification_center(cx).update(cx, |center, cx| {
                    center.push(
                        Notification::error(
                            "Could not open background session",
                            "The session could not be attached.",
                        )
                        .source("terminal")
                        .details(err)
                        .toast_for(Duration::from_secs(8)),
                        cx,
                    );
                });
                return;
            }
        };
        let (session_id, handle, scrollback_id) = adopted;
        let pane_id = self.alloc_pane();
        let tab_id = self.tabs.update(cx, |s, cx| {
            s.open_workspace(session_id, session.cwd.clone(), cx)
        });
        let view = self.new_terminal_view(handle, window, cx);
        self.panes.insert(
            pane_id,
            PaneEntry {
                session_id,
                view,
                scrollback_id,
            },
        );
        self.register_pane(pane_id, PaneKind::Terminal);
        self.layouts.insert(tab_id, WorkspaceLayout::new(pane_id));
        self.focus_active(window, cx);
        self.save_session_soon(cx);
    }
}

impl Workspace {
    /// `Terminal: Restart Host`: stop the background host with all its
    /// sessions and start a fresh one.
    pub(crate) fn restart_host_command(&self, cx: &mut Context<Self>) {
        if terminal_settings(cx).session_host() != SessionHostMode::Detached {
            notification_center(cx).update(cx, |center, cx| {
                center.push(
                    Notification::info(
                        "Background host is off",
                        "Enable the detached session host in Settings first.",
                    ),
                    cx,
                )
            });
            return;
        }
        let control = host_control(cx);
        cx.spawn(async move |_this, cx| {
            let note = match control.restart().await {
                Ok(()) => {
                    Notification::success("Background host restarted", "Started a fresh host.")
                }
                Err(error) => Notification::error(
                    "Background host restart failed",
                    "Could not start a fresh host.",
                )
                .details(error),
            }
            .source("terminal")
            .toast_for(Duration::from_secs(8));
            cx.update(|cx| notification_center(cx).update(cx, |center, cx| center.push(note, cx)))
                .ok();
        })
        .detach();
    }

    /// `Terminal: Quit and Stop All Sessions`: save the session snapshot like a
    /// normal window close, stop the background host with all its sessions,
    /// then quit. App-bound sessions end with the process as usual. Never
    /// blocks the UI thread: the host call has a hard timeout, and a timeout
    /// is logged and the app quits anyway.
    pub(crate) fn quit_and_stop_all_sessions(&self, cx: &mut App) {
        let save = (terminal_settings(cx).session_host() == SessionHostMode::Detached).then(|| {
            let capture = self.session_capture(cx);
            let data_dir = labonair_filesystem::paths::data_dir();
            cx.background_executor().spawn(async move {
                super::persist_scrollback_captures(&data_dir, capture.scrollbacks);
            })
        });
        let control = host_control(cx);
        cx.spawn(async move |cx| {
            if let Some(save) = save {
                save.await;
            }
            if let Err(error) = control.stop_all().await {
                tracing::warn!(%error, "background host not stopped before quit");
            }
            let _ = cx.update(|cx| cx.quit());
        })
        .detach();
    }
}
