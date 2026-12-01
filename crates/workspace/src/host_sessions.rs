// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Workspace side of the detached session host (ADR 0009) outside of pane
//! creation and restore: recovered ("orphaned") sessions and quitting with
//! every session stopped.

use gpui::{App, Context, Window};
use labonair_notifications::{notification_center, Notification};
use labonair_settings::content::terminal::{OrphanSessions, SessionHostMode};
use labonair_terminal::{BackgroundSession, HostControl, SessionStatus};
use std::collections::HashSet;
use std::time::Duration;

/// Upper bound on awaiting the scrollback save when quitting.
const QUIT_SCROLLBACK_TIMEOUT: Duration = Duration::from_secs(2);

use crate::pane::{PaneId, WorkspaceLayout};
use crate::pane_kind::PaneKind;
use crate::session_lifecycle::{
    close_action, orphan_plan, quit_action, CloseAction, CloseFacts, QuitAction, QuitMode,
};
use crate::tabs::Tab;
use crate::{terminal_settings, PaneEntry, Workspace};

/// Notification actions of the "background sessions found" offer.
pub(crate) const ORPHANS_OPEN_ACTION: &str = "terminal-orphans-open";
pub(crate) const ORPHANS_MANAGE_ACTION: &str = "terminal-orphans-manage";
/// Confirming action of the `Restart` prompt (R-06).
pub(crate) const HOST_RESTART_ACTION: &str = "terminal-host-restart-confirm";

/// Body of the restart confirmation: the host is shared by every window and
/// app instance, so the count and the reach are stated up front.
pub(crate) fn restart_prompt(sessions: usize) -> String {
    let what = if sessions == 1 {
        "1 session".to_string()
    } else {
        format!("{sessions} sessions")
    };
    format!("Restarting ends {what} in ALL app windows and instances connected to this host.")
}

/// Inline confirm label on the SSH loading screen (`None` = count unknown).
pub(crate) fn restart_confirm_label(sessions: Option<usize>) -> String {
    match sessions {
        Some(n) => format!("Confirm: end {n} sessions in all windows"),
        None => "Confirm restart (ends sessions in all windows)".to_string(),
    }
}

/// Context-menu actions on a hosted session (K-04); the same operations as
/// the `terminal::Detach` / `KillSession` commands and Manage Terminals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostedAction {
    Detach,
    Kill,
    ShowInTerminals,
    CopyInfo,
}

/// `(menu item id, label, action)` of the hosted-session menu entries. Only
/// offered for hosted terminals; empty otherwise.
pub fn hosted_menu_specs(hosted: bool) -> Vec<(&'static str, &'static str, HostedAction)> {
    if !hosted {
        return Vec::new();
    }
    vec![
        (
            "host-detach",
            "Detach (keep session running)",
            HostedAction::Detach,
        ),
        ("host-kill", "Kill Session", HostedAction::Kill),
        (
            "host-show",
            "Show in Terminals",
            HostedAction::ShowInTerminals,
        ),
        ("host-info", "Copy Session Info", HostedAction::CopyInfo),
    ]
}

/// Plain-text summary for `Copy Session Info`: ids and state only.
pub(crate) fn session_info_text(
    host_id: u64,
    label: &str,
    cwd: Option<&str>,
    attached: u32,
    state: &str,
) -> String {
    format!(
        "Host session: {host_id}\nLabel: {label}\nCwd: {}\nAttached views: {attached}\nState: {state}",
        cwd.unwrap_or("-")
    )
}

/// The persisted identity of a tab being closed: its Space and itself. Its own
/// scrollback references do not count as "referenced elsewhere".
pub(crate) type ClosingTab = (
    labonair_workspace_storage::SpaceId,
    labonair_workspace_storage::TabId,
);

/// A live hosted session whose last local view is closing; the host session
/// ends unless another Space references it.
pub(crate) struct HostedEnd {
    host_id: u64,
    /// The pane tag persisted Spaces reference it by.
    key: String,
    facts: CloseFacts,
    closing: ClosingTab,
}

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

    /// Host ids of every hosted pane this window holds.
    fn adopted_host_ids(&self, cx: &App) -> Vec<u64> {
        self.panes
            .values()
            .filter_map(|entry| entry.view.read(cx).handle().host_session_id())
            .collect()
    }

    pub(crate) fn closing_ref(&self, tab: &Tab, cx: &App) -> Option<ClosingTab> {
        let space = self.spaces.read(cx).get(tab.space_id)?.shared_id;
        Some((space, tab.shared_id))
    }

    /// What is known about `pane`'s hosted session; `None` for any other pane.
    fn hosted_close_facts(&self, pane: PaneId, cx: &App) -> Option<(CloseFacts, u64, String)> {
        let entry = self.panes.get(&pane)?;
        let handle = entry.view.read(cx).handle();
        let host_id = handle.host_session_id()?;
        let key = self
            .ssh_tabs
            .get(&entry.session_id)
            .map_or_else(|| entry.scrollback_id.clone(), |ssh| ssh.ssh_id.clone());
        let facts = CloseFacts {
            hosted: true,
            exited: matches!(handle.status(), SessionStatus::Exited(_)),
            attached_count: handle
                .hosted_attachment_status()
                .map_or(0, |s| s.attached_count),
            // Unknown without I/O; `end_hosted_session` asks the store.
            referenced_by_other_space: false,
            foreground_running: handle.has_foreground_job(),
            explicit_detach: self.detaching_pane == Some(pane),
        };
        Some((facts, host_id, key))
    }

    /// Whether closing `pane` would kill a foreground job in a hosted session
    /// (asks first through the existing close confirmation). Assumes nothing
    /// else references the session: a possible extra prompt, never a missed one.
    pub(crate) fn pane_close_ends_foreground_job(&self, pane: PaneId, cx: &App) -> bool {
        self.hosted_close_facts(pane, cx)
            .is_some_and(|(facts, ..)| close_action(&facts) == CloseAction::EndSessionAfterConfirm)
    }

    /// The live hosted session of `pane` that closing may end. An exited one
    /// is acknowledged by its view detaching, so it is not listed here.
    pub(crate) fn hosted_session_to_end(
        &self,
        pane: PaneId,
        closing: ClosingTab,
        cx: &App,
    ) -> Option<HostedEnd> {
        let (facts, host_id, key) = self.hosted_close_facts(pane, cx)?;
        (!facts.exited && close_action(&facts) != CloseAction::Detach).then_some(HostedEnd {
            host_id,
            key,
            facts,
            closing,
        })
    }

    /// Ends the host session unless a persisted tab elsewhere still references
    /// it. The reference lookup runs off the UI thread; a failed lookup keeps
    /// the session (detach only).
    pub(crate) fn end_hosted_session(&self, end: HostedEnd, cx: &mut Context<Self>) {
        let storage = self.shared_storage.clone();
        let control = host_control(cx);
        cx.spawn(async move |_this, cx| {
            let referenced = match storage {
                Some(storage) => {
                    let (key, (space, tab)) = (end.key.clone(), end.closing);
                    cx.background_executor()
                        .spawn(async move {
                            storage.scrollback_key_referenced_outside(&key, space, tab)
                        })
                        .await
                        .unwrap_or(true)
                }
                None => false,
            };
            let facts = CloseFacts {
                referenced_by_other_space: referenced,
                ..end.facts
            };
            if close_action(&facts) == CloseAction::Detach {
                return;
            }
            if let Err(error) = control.kill(end.host_id).await {
                tracing::warn!(%error, "could not end the closed terminal's host session");
            }
        })
        .detach();
    }

    /// Startup: sort the unclaimed background sessions by
    /// `terminal.orphanSessions` (ADR 0026), never opening them silently
    /// unless the user chose `open`.
    pub(crate) fn open_background_sessions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.handle_orphans(terminal_settings(cx).orphan_sessions(), false, window, cx);
    }

    /// `Terminal: Background Host — Open Orphaned Sessions`: open every live
    /// session no tab shows as a new tab (ADR 0026).
    pub fn recover_background_sessions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.handle_orphans(OrphanSessions::Open, true, window, cx);
    }

    /// `explicit`: a user command, so sessions a Space still references count
    /// as unclaimed and an empty result is reported.
    fn handle_orphans(
        &mut self,
        mode: OrphanSessions,
        explicit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let control = host_control(cx);
        let storage = self.shared_storage.clone().filter(|_| !explicit);
        cx.spawn_in(window, async move |this, cx| {
            let alive = control.list().await.unwrap_or_default();
            let space_tags: HashSet<String> = match storage {
                Some(storage) => cx
                    .background_executor()
                    .spawn(async move { storage.referenced_scrollback_keys() })
                    .await
                    .unwrap_or_default()
                    .into_iter()
                    .collect(),
                None => HashSet::new(),
            };
            let ack = this
                .update_in(cx, |this, window, cx| {
                    let plan = orphan_plan(&alive, &this.adopted_host_ids(cx), &space_tags, mode);
                    if explicit && plan.open.is_empty() && plan.ack.is_empty() {
                        notification_center(cx).update(cx, |center, cx| {
                            center.push(
                                Notification::info("No background sessions", "Nothing to recover.")
                                    .source("terminal")
                                    .dedupe_key("terminal:no-background-sessions"),
                                cx,
                            );
                        });
                    }
                    for session in &plan.open {
                        this.open_adopted_tab(session, window, cx);
                    }
                    if !plan.offer.is_empty() && this.orphans_offered.is_none() {
                        this.offer_orphans(plan.offer.len(), cx);
                    }
                    plan.ack
                })
                .unwrap_or_default();
            for id in ack {
                if let Err(error) = control.ack(id).await {
                    tracing::warn!(%error, "could not clear an ended background session");
                }
            }
        })
        .detach();
    }

    /// The one actionable notification for live orphans, once per start.
    fn offer_orphans(&mut self, count: usize, cx: &mut Context<Self>) {
        let title = if count == 1 {
            "1 background session found".to_string()
        } else {
            format!("{count} background sessions found")
        };
        let id = notification_center(cx).update(cx, |center, cx| {
            center.push(
                Notification::info(
                    title,
                    "Terminals are still running in the background host and no tab shows them.",
                )
                .source("terminal")
                .dedupe_key("terminal:orphan-sessions")
                .action(ORPHANS_OPEN_ACTION, "Open")
                .action(ORPHANS_MANAGE_ACTION, "Manage")
                .toast_for(Duration::from_secs(15)),
                cx,
            )
        });
        self.orphans_offered = id;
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
    /// Whether the detached session host is enabled; tells the user if not.
    fn require_host(&self, cx: &mut Context<Self>) -> bool {
        if terminal_settings(cx).session_host() == SessionHostMode::Detached {
            return true;
        }
        notification_center(cx).update(cx, |center, cx| {
            center.push(
                Notification::info(
                    "Background host is off",
                    "Enable the detached session host in Settings first.",
                ),
                cx,
            )
        });
        false
    }

    /// `Terminal: Background Host — Restart`: ask first (it ends the sessions
    /// of every window), then [`Self::restart_host_now`] on confirmation.
    pub(crate) fn restart_host_command(&mut self, cx: &mut Context<Self>) {
        if !self.require_host(cx) {
            return;
        }
        let control = host_control(cx);
        cx.spawn(async move |this, cx| {
            let sessions = control.list().await.map_or(0, |list| list.len());
            this.update(cx, |this, cx| {
                this.host_restart_offered = notification_center(cx).update(cx, |center, cx| {
                    center.push(
                        Notification::warning("Restart background host?", restart_prompt(sessions))
                            .source("terminal")
                            .dedupe_key("terminal:host-restart-confirm")
                            .action(HOST_RESTART_ACTION, "Restart host"),
                        cx,
                    )
                });
            })
            .ok();
        })
        .detach();
    }

    /// Stop the background host with all its sessions and start a fresh one.
    pub(crate) fn restart_host_now(&self, cx: &mut Context<Self>) {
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

    /// The focused pane's hosted session: `(pane, host session id)`.
    fn active_hosted(&self, cx: &App) -> Option<(PaneId, u64)> {
        let (_, pane) = self.active_pane(cx)?;
        let id = self
            .panes
            .get(&pane)?
            .view
            .read(cx)
            .handle()
            .host_session_id()?;
        Some((pane, id))
    }

    fn notify_not_hosted(cx: &mut Context<Self>) {
        notification_center(cx).update(cx, |center, cx| {
            center.push(
                Notification::info(
                    "Not a background-host terminal",
                    "This command applies to terminals running in the background session host.",
                )
                .source("terminal")
                .dedupe_key("terminal:not-hosted"),
                cx,
            )
        });
    }

    /// `Terminal: Kill Session`: end the focused hosted session. A running
    /// foreground job goes through the close confirmation (ADR 0026); else the
    /// session ends at once, like `Close` in Manage Terminals.
    pub(crate) fn kill_active_hosted_session(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((pane, host_id)) = self.active_hosted(cx) else {
            Self::notify_not_hosted(cx);
            return;
        };
        if self.pane_close_ends_foreground_job(pane, cx) {
            self.close_pane_id(pane, window, cx);
        } else {
            self.kill_background_terminal(host_id, window, cx);
        }
    }

    /// `Terminal: Detach`: close the focused hosted pane's view, keep its
    /// session running (it shows up as an orphan in Manage Terminals).
    pub(crate) fn detach_active_hosted_session(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((pane, _)) = self.active_hosted(cx) else {
            Self::notify_not_hosted(cx);
            return;
        };
        self.detach_hosted_pane(pane, window, cx);
    }

    /// Close `pane` through the normal close path with the lifecycle table's
    /// explicit-detach row (no confirmation, the session survives).
    pub(crate) fn detach_hosted_pane(
        &mut self,
        pane: PaneId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tab_of_pane(pane) else {
            return;
        };
        self.detaching_pane = Some(pane);
        if self.layouts.get(&tab).map_or(1, |l| l.len()) <= 1 {
            self.do_close(tab, window, cx);
        } else {
            self.do_close_pane(pane, window, cx);
        }
        self.detaching_pane = None;
    }

    /// Run a hosted-session menu action on `pane`.
    pub(crate) fn run_hosted_action(
        &mut self,
        pane: PaneId,
        action: HostedAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self
            .panes
            .get(&pane)
            .and_then(|e| e.view.read(cx).handle().host_session_id())
        else {
            Self::notify_not_hosted(cx);
            return;
        };
        match action {
            HostedAction::Detach => self.detach_hosted_pane(pane, window, cx),
            HostedAction::Kill => {
                if self.pane_close_ends_foreground_job(pane, cx) {
                    self.close_pane_id(pane, window, cx);
                } else {
                    self.kill_background_terminal(id, window, cx);
                }
            }
            HostedAction::ShowInTerminals => cx.emit(crate::WorkspaceEvent::ManageTerminals),
            HostedAction::CopyInfo => {
                let handle = self.panes[&pane].view.read(cx).handle().clone();
                let tab = self
                    .tab_of_pane(pane)
                    .and_then(|t| self.tabs.read(cx).get(t).cloned());
                let state = match handle.status() {
                    SessionStatus::Exited(code) => format!("exited ({code})"),
                    _ => "running".to_string(),
                };
                let text = session_info_text(
                    id,
                    &tab.as_ref().map(|t| t.label()).unwrap_or_default(),
                    tab.as_ref().and_then(|t| t.data.cwd.as_deref()),
                    handle
                        .hosted_attachment_status()
                        .map_or(1, |s| s.attached_count),
                    &state,
                );
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
            }
        }
    }

    /// `Terminal: Take Resize Control` (the shared-view banner action).
    pub(crate) fn take_terminal_resize_control(&mut self, cx: &mut Context<Self>) {
        let Some(view) = self
            .active_hosted(cx)
            .and_then(|(pane, _)| self.panes.get(&pane))
        else {
            Self::notify_not_hosted(cx);
            return;
        };
        let result = view.view.read(cx).handle().request_host_resize_control();
        labonair_notifications::notify_err("Could not take terminal resize control", result, cx);
    }

    /// `Terminal: Reconnect to Host` (the host-disconnected banner action).
    pub(crate) fn reconnect_terminal_to_host(&mut self, cx: &mut Context<Self>) {
        let Some(view) = self
            .active_hosted(cx)
            .and_then(|(pane, _)| self.panes.get(&pane))
        else {
            Self::notify_not_hosted(cx);
            return;
        };
        let result = view.view.read(cx).handle().reattach();
        labonair_notifications::notify_err("Could not reattach the session", result, cx);
    }

    /// `Terminal: Background Host — Show Status`.
    pub(crate) fn show_host_status(&mut self, cx: &mut Context<Self>) {
        if !self.require_host(cx) {
            return;
        }
        let control = host_control(cx);
        cx.spawn(async move |_this, cx| {
            let note = match control.list().await {
                Ok(sessions) => {
                    let exited = sessions.iter().filter(|s| s.exited).count();
                    Notification::info(
                        "Background host",
                        format!("{} sessions, {exited} exited.", sessions.len()),
                    )
                }
                Err(error) => {
                    Notification::error("Background host", "Could not read the host state.")
                        .details(error)
                }
            }
            .source("terminal")
            .toast_for(Duration::from_secs(8));
            cx.update(|cx| notification_center(cx).update(cx, |center, cx| center.push(note, cx)))
                .ok();
        })
        .detach();
    }

    /// `Terminal: Background Host — Remove Exited Sessions`.
    pub(crate) fn remove_exited_background_sessions(&mut self, cx: &mut Context<Self>) {
        if !self.require_host(cx) {
            return;
        }
        let control = host_control(cx);
        cx.spawn(async move |_this, cx| {
            let note = match control.remove_exited().await {
                Ok(()) => Notification::success(
                    "Exited sessions removed",
                    "The background host forgot its exited sessions.",
                ),
                Err(error) => Notification::error(
                    "Could not remove exited sessions",
                    "The background host did not respond.",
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
    pub fn quit_and_stop_all_sessions(&mut self, cx: &mut Context<Self>) {
        let save = (terminal_settings(cx).session_host() == SessionHostMode::Detached).then(|| {
            let capture = self.session_capture(cx);
            let data_dir = labonair_filesystem::paths::data_dir();
            cx.background_executor().spawn(async move {
                let saved =
                    crate::shared_workspace::run_bounded(QUIT_SCROLLBACK_TIMEOUT, move || {
                        super::persist_scrollback_captures(&data_dir, capture.scrollbacks)
                    });
                if saved.is_none() {
                    tracing::warn!("scrollback save timed out before quit; quitting anyway");
                }
            })
        });
        let control = host_control(cx);
        cx.spawn(async move |this, cx| {
            if let Some(save) = save {
                save.await;
            }
            if quit_action(QuitMode::StopAllSessions) == QuitAction::StopAll {
                if let Err(error) = control.stop_all().await {
                    tracing::warn!(%error, "background host not stopped before quit");
                }
            }
            // Commit the last layout and drop the lease (bounded), as a window
            // close does; `cx.quit()` does not run the window-close hook.
            let _ = this.update(cx, |this, cx| this.release_shared_lease(cx));
            let _ = cx.update(|cx| cx.quit());
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosted_menu_only_for_hosted_terminals() {
        assert!(hosted_menu_specs(false).is_empty());
        let labels: Vec<_> = hosted_menu_specs(true).iter().map(|s| s.1).collect();
        assert_eq!(
            labels,
            [
                "Detach (keep session running)",
                "Kill Session",
                "Show in Terminals",
                "Copy Session Info"
            ]
        );
    }

    #[test]
    fn session_info_is_plain_text() {
        assert_eq!(
            session_info_text(7, "Ciel", Some("/work/Ciel"), 2, "running"),
            "Host session: 7\nLabel: Ciel\nCwd: /work/Ciel\nAttached views: 2\nState: running"
        );
        assert!(session_info_text(1, "x", None, 1, "exited (0)").contains("Cwd: -"));
    }

    #[test]
    fn restart_confirm_label_covers_known_and_unknown_count() {
        assert!(restart_confirm_label(Some(3)).contains("end 3 sessions in all windows"));
        assert!(restart_confirm_label(None).contains("all windows"));
    }

    #[test]
    fn restart_prompt_states_the_count_and_all_windows() {
        let one = restart_prompt(1);
        assert!(one.contains("1 session ") && one.contains("ALL app windows"));
        assert!(restart_prompt(0).contains("0 sessions"));
        assert!(restart_prompt(5).contains("5 sessions"));
    }
}
