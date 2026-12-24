// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Workspace side of the detached session host (ADR 0006) outside of pane
//! creation and restore: sweeping sessions no pane holds (ADR 0008) and quitting
//! with every session stopped.

use gpui::{App, Context, Task, Window};
use labonair_commands::DecisionSender;
use labonair_commands_core::{Actor, CommandError, CommandResult, Decision};
use labonair_notifications::notification_center;
use labonair_terminal::{BackgroundSession, HostControl, HostedLink, SessionStatus};
use std::collections::HashSet;
use tokio::sync::oneshot;

use crate::host_sessions_notices as notices;
use crate::pane::{PaneId, WorkspaceLayout};
use crate::pane_kind::PaneKind;
use crate::session_lifecycle::{
    close_action, quit_action, sweep_plan, CloseAction, CloseFacts, QuitAction, QuitMode,
};
use crate::tabs::Tab;
use crate::{terminal_settings, AdoptedSession, PaneEntry, Workspace};

/// What the next render does for panes whose lost session waits for a resume.
pub(crate) enum ResumeStep {
    Idle,
    /// Ask for one server reconnect; the pending panes stay queued.
    Reconnect,
    Resume(Vec<PaneId>),
}

/// Panes whose lost session is resumed on the next render (needs a window).
#[derive(Default)]
pub(crate) struct ResumeQueue {
    panes: Vec<PaneId>,
    reconnect_requested: bool,
}

impl ResumeQueue {
    pub(crate) fn queue(&mut self, pane: PaneId) {
        self.panes.push(pane);
    }

    pub(crate) fn next_step(&mut self, server_down: bool) -> ResumeStep {
        if self.panes.is_empty() {
            return ResumeStep::Idle;
        }
        if server_down {
            return if std::mem::replace(&mut self.reconnect_requested, true) {
                ResumeStep::Idle
            } else {
                ResumeStep::Reconnect
            };
        }
        self.reconnect_requested = false;
        ResumeStep::Resume(std::mem::take(&mut self.panes))
    }
}

pub(crate) enum PendingHostConfirmation {
    RestartBackgroundHost(oneshot::Sender<CommandResult>),
    QuitAndStopAllSessions(DecisionSender),
    KillBackgroundSession {
        id: u64,
        label: String,
        reply: oneshot::Sender<CommandResult>,
    },
}

/// Context-menu actions on a hosted terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostedAction {
    /// The recovery command of the pane's [`labonair_terminal::HostedLink`].
    Recover(labonair_commands_core::CommandId),
    Kill,
    ShowInTerminals,
    CopyInfo,
    /// `Terminal: Background Host — Show Status`.
    Details,
    ShowHostLog,
    ClosePane,
    EditHost,
    /// Show or hide the SSH connection log inside the pane's notice.
    ToggleSshLog,
}

/// `(menu item id, label, action)` of the host-session menu entries of a
/// terminal.
pub(crate) fn hosted_menu_specs() -> Vec<(&'static str, &'static str, HostedAction)> {
    vec![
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

/// The control contract of the background host (ADR 0006): async, never
/// blocks the UI thread, every call has a hard timeout.
pub(crate) fn host_control(cx: &App) -> HostControl {
    HostControl::new(
        crate::WorkspaceDirs::data(cx),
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
    ) -> Vec<(BackgroundSession, Option<String>)> {
        sessions
            .iter()
            .map(|session| {
                let tab = self
                    .panes
                    .terminals()
                    .find(|(_, entry)| entry.view.read(cx).handle().host_session_id() == session.id)
                    .and_then(|(pane, _)| self.tab_of_pane(pane))
                    .and_then(|tab| {
                        self.tabs
                            .read(cx)
                            .get(tab)
                            .map(|tab| crate::command_exec::tab_public(tab.shared_id))
                    });
                (session.clone(), tab)
            })
            .collect()
    }

    pub(crate) fn open_background_session_command(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<CommandResult> {
        let control = host_control(cx);
        let (reply, receiver) = oneshot::channel();
        cx.spawn_in(window, async move |this, cx| {
            let session = control
                .list()
                .await
                .map_err(CommandError::failed)?
                .into_iter()
                .find(|session| session.id == id)
                .ok_or_else(|| CommandError::no_target("the background session does not exist"))?;
            this.update_in(cx, |this, window, cx| {
                this.open_adopted_tab(&session, window, cx, Some(reply));
            })
            .map_err(|_| CommandError::unavailable("the workspace is gone"))?;
            receiver.await.unwrap_or_else(|_| {
                Err(CommandError::unavailable(
                    "the workspace closed before the session opened",
                ))
            })
        })
    }

    fn close_background_session_views(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let panes = self
            .panes
            .terminals()
            .filter(|(_, entry)| entry.view.read(cx).handle().host_session_id() == id)
            .map(|(pane, entry)| (pane, entry.session_id))
            .collect::<Vec<_>>();
        for (pane, session_id) in panes {
            self.registry.close(session_id);
            self.do_close_pane(pane, window, cx);
        }
    }

    pub(crate) fn kill_background_session_command(
        &mut self,
        id: u64,
        actor: Actor,
        force: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<CommandResult> {
        let control = host_control(cx);
        cx.spawn_in(window, async move |this, cx| {
            let session = control
                .list()
                .await
                .map_err(CommandError::failed)?
                .into_iter()
                .find(|session| session.id == id)
                .ok_or_else(|| CommandError::no_target("the background session does not exist"))?;
            if actor == Actor::Automation && !force {
                return Err(CommandError::confirmation_required(
                    "killing a background session ends it; repeat with `force`",
                ));
            }
            let (reply, receiver) = oneshot::channel();
            this.update_in(cx, |this, window, cx| {
                if actor == Actor::User && !force {
                    this.queue_host_confirmation(
                        PendingHostConfirmation::KillBackgroundSession {
                            id,
                            label: session
                                .label
                                .clone()
                                .or_else(|| session.title.clone())
                                .unwrap_or_else(|| format!("Terminal {id}")),
                            reply,
                        },
                        cx,
                    )
                } else {
                    this.end_background_session(id, reply, window, cx);
                    Ok(serde_json::Value::Null)
                }
            })
            .map_err(|_| CommandError::unavailable("the workspace is gone"))??;
            receiver.await.unwrap_or_else(|_| {
                Err(CommandError::unavailable(
                    "the workspace closed before the session ended",
                ))
            })
        })
    }

    fn end_background_session(
        &mut self,
        id: u64,
        reply: oneshot::Sender<CommandResult>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let control = host_control(cx);
        cx.spawn_in(window, async move |this, cx| {
            let result = match control.kill(id).await {
                Ok(()) => this
                    .update_in(cx, |this, window, cx| {
                        this.close_background_session_views(id, window, cx);
                        Ok(serde_json::Value::Null)
                    })
                    .unwrap_or_else(|_| Err(CommandError::unavailable("the workspace is gone"))),
                Err(error) => Err(CommandError::failed(error)),
            };
            let _ = reply.send(result);
        })
        .detach();
    }

    /// Host ids of every hosted pane this window holds.
    fn adopted_host_ids(&self, cx: &App) -> Vec<u64> {
        self.panes
            .terminals()
            .map(|(_, e)| e)
            .map(|entry| entry.view.read(cx).handle().host_session_id())
            .chain(self.attaching_sessions.iter().copied())
            .collect()
    }

    pub(crate) fn closing_ref(&self, tab: &Tab, cx: &App) -> Option<ClosingTab> {
        let space = self.spaces.read(cx).get(tab.space_id)?.shared_id;
        Some((space, tab.shared_id))
    }

    /// What is known about `pane`'s hosted session; `None` for any other pane.
    fn hosted_close_facts(&self, pane: PaneId, cx: &App) -> Option<(CloseFacts, u64, String)> {
        let entry = self.panes.terminal(pane)?;
        let handle = entry.view.read(cx).handle();
        let host_id = handle.host_session_id();
        let key = self
            .panes
            .ssh(pane)
            .map_or_else(|| entry.scrollback_id.clone(), |ssh| ssh.ssh_id.clone());
        let facts = CloseFacts {
            exited: matches!(handle.status(), SessionStatus::Exited(_)),
            // Unknown without I/O; `end_hosted_session` asks the store.
            referenced_by_other_space: false,
            foreground_running: handle.has_foreground_job(),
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
        (!facts.exited && close_action(&facts) != CloseAction::KeepReferenced).then_some(
            HostedEnd {
                host_id,
                key,
                facts,
                closing,
            },
        )
    }

    /// Ends the host session unless a persisted tab elsewhere still references
    /// it. The reference lookup runs off the UI thread; a failed lookup keeps
    /// the session (detach only).
    pub(crate) fn end_hosted_session(&self, end: HostedEnd, cx: &mut Context<Self>) {
        let keys = self.server_workspace.update(cx, |server, cx| {
            server.scrollback_keys(Some(end.closing), cx)
        });
        let control = host_control(cx);
        cx.spawn(async move |_this, _cx| {
            let referenced = keys.await.map_or(true, |keys| keys.contains(&end.key));
            let facts = CloseFacts {
                referenced_by_other_space: referenced,
                ..end.facts
            };
            if close_action(&facts) == CloseAction::KeepReferenced {
                return;
            }
            if let Err(error) = control.kill(end.host_id).await {
                tracing::warn!(%error, "could not end the closed terminal's host session");
            }
        })
        .detach();
    }

    /// Startup and after joining a Space: end the host sessions no pane holds
    /// (no session outlives its pane, ADR 0008) and acknowledge exited ones.
    pub(crate) fn sweep_unheld_sessions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let control = host_control(cx);
        let keys = self
            .server_workspace
            .update(cx, |server, cx| server.scrollback_keys(None, cx));
        cx.spawn_in(window, async move |this, cx| {
            let alive = control.list().await.unwrap_or_default();
            let space_tags: Option<HashSet<String>> = match keys.await {
                Ok(keys) => Some(keys.into_iter().collect()),
                Err(error) => {
                    tracing::warn!(%error, "could not look up Space sessions; keeping all");
                    None
                }
            };
            let plan = this
                .update_in(cx, |this, _window, cx| {
                    sweep_plan(&alive, &this.adopted_host_ids(cx), space_tags.as_ref())
                })
                .unwrap_or_default();
            for id in plan.ack {
                if let Err(error) = control.ack(id).await {
                    tracing::warn!(%error, "could not clear an ended session");
                }
            }
            for id in plan.end {
                if let Err(error) = control.kill(id).await {
                    tracing::warn!(%error, "could not end a session no pane holds");
                }
            }
        })
        .detach();
    }

    /// The tab appears once the attach succeeded.
    pub(crate) fn open_adopted_tab(
        &mut self,
        session: &BackgroundSession,
        window: &mut Window,
        cx: &mut Context<Self>,
        reply: Option<oneshot::Sender<CommandResult>>,
    ) {
        let host_session_id = session.id;
        if self.attaching_sessions.contains(&host_session_id) {
            if let Some(reply) = reply {
                let _ = reply.send(Err(CommandError::unavailable(
                    "the background session is already opening",
                )));
            }
            return;
        }
        let scrollback_id = session
            .pane_tag
            .clone()
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let adopted = match self.adopt_hosted_session(host_session_id, scrollback_id, cx) {
            Ok(adopted) => adopted,
            Err(err) => {
                if let Some(reply) = reply {
                    let _ = reply.send(Err(CommandError::failed(err)));
                } else {
                    notification_center(cx).update(cx, |center, cx| {
                        center.push(notices::open_session_failed(err), cx);
                    });
                }
                return;
            }
        };
        self.attaching_sessions.insert(host_session_id);
        let cwd = session.cwd.clone();
        cx.spawn_in(window, async move |this, cx| {
            let AdoptedSession {
                session_id,
                handle,
                scrollback_id,
                attached,
            } = adopted;
            let attached = attached
                .await
                .unwrap_or_else(|_| Err("the attach was abandoned".to_string()));
            this.update_in(cx, |this, window, cx| {
                this.attaching_sessions.remove(&host_session_id);
                if let Err(err) = attached {
                    this.registry.close(session_id);
                    if let Some(reply) = reply {
                        let _ = reply.send(Err(CommandError::failed(err)));
                    } else {
                        notification_center(cx).update(cx, |center, cx| {
                            center.push(notices::open_session_failed(err), cx);
                        });
                    }
                    return;
                }
                let pane_id = this.alloc_pane();
                let tab_id = this
                    .tabs
                    .update(cx, |s, cx| s.open_workspace(session_id, cwd, cx));
                let view = this.new_terminal_view(handle, tab_id, pane_id, window, cx);
                this.panes.set_terminal(
                    pane_id,
                    PaneEntry {
                        session_id,
                        view,
                        scrollback_id,
                    },
                );
                this.register_pane(pane_id, PaneKind::Terminal);
                this.layouts.insert(tab_id, WorkspaceLayout::new(pane_id));
                this.focus_active(window, cx);
                let result = this.created(tab_id, pane_id, cx);
                if let Some(reply) = reply {
                    let _ = reply.send(Ok(result));
                }
            })
            .ok();
        })
        .detach();
    }
}

impl Workspace {
    /// `Terminal: Background Host — Restart`: ask first (it ends the sessions
    /// of every window), then [`Self::restart_host_now`] on confirmation.
    pub(crate) fn restart_host_command(&mut self, cx: &mut Context<Self>) {
        labonair_commands::dispatch_user(
            cx,
            labonair_terminal::command_ids::RESTART_BACKGROUND_HOST,
            serde_json::Value::Null,
        );
    }

    pub(crate) fn restart_background_host_command(
        &mut self,
        actor: Actor,
        force: bool,
        cx: &mut Context<Self>,
    ) -> Task<CommandResult> {
        if actor == Actor::Automation && !force {
            return Task::ready(Err(CommandError::confirmation_required(
                "restarting the background host ends its sessions; repeat with `force`",
            )));
        }
        if actor == Actor::Automation {
            return self.restart_host_now(cx);
        }
        let (reply, receiver) = oneshot::channel();
        match self
            .queue_host_confirmation(PendingHostConfirmation::RestartBackgroundHost(reply), cx)
        {
            Ok(_) => cx.spawn(async move |_, _| {
                receiver.await.unwrap_or_else(|_| {
                    Err(CommandError::unavailable(
                        "the workspace closed before the host restarted",
                    ))
                })
            }),
            Err(error) => Task::ready(Err(error)),
        }
    }

    pub(crate) fn quit_stop_all_sessions_command(
        &mut self,
        actor: Actor,
        force: bool,
        reply: DecisionSender,
        cx: &mut Context<Self>,
    ) -> CommandResult {
        if actor == Actor::Automation && !force {
            return Err(CommandError::confirmation_required(
                "quitting and stopping all sessions requires confirmation; repeat with `force`",
            ));
        }
        if actor == Actor::Automation {
            self.quit_and_stop_all_sessions(cx);
            reply.send(Decision::Confirmed);
            return Ok(serde_json::Value::Null);
        }
        self.queue_host_confirmation(PendingHostConfirmation::QuitAndStopAllSessions(reply), cx)
    }

    fn queue_host_confirmation(
        &mut self,
        pending: PendingHostConfirmation,
        cx: &mut Context<Self>,
    ) -> CommandResult {
        if self.pending_host_confirmation.is_some() || self.closing.is_asking() {
            return Err(CommandError::unavailable(
                "another confirmation is already waiting for an answer",
            ));
        }
        self.pending_host_confirmation = Some(pending);
        cx.notify();
        Ok(serde_json::Value::Null)
    }

    pub(crate) fn cancel_host_confirmation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(pending) = self.pending_host_confirmation.take() {
            match pending {
                PendingHostConfirmation::QuitAndStopAllSessions(reply) => {
                    reply.send(Decision::Cancelled)
                }
                PendingHostConfirmation::RestartBackgroundHost(reply) => {
                    let _ = reply.send(Err(CommandError::cancelled()));
                }
                PendingHostConfirmation::KillBackgroundSession { reply, .. } => {
                    let _ = reply.send(Err(CommandError::cancelled()));
                }
            }
            self.focus_active(window, cx);
            cx.notify();
        }
    }

    pub(crate) fn confirm_host_confirmation(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pending) = self.pending_host_confirmation.take() else {
            return;
        };
        match pending {
            PendingHostConfirmation::RestartBackgroundHost(reply) => {
                let task = self.restart_host_now(cx);
                cx.spawn(async move |_, _| {
                    let _ = reply.send(task.await);
                })
                .detach();
            }
            PendingHostConfirmation::QuitAndStopAllSessions(reply) => {
                self.quit_and_stop_all_sessions(cx);
                reply.send(Decision::Confirmed);
            }
            PendingHostConfirmation::KillBackgroundSession { id, reply, .. } => {
                self.end_background_session(id, reply, window, cx);
            }
        }
        cx.notify();
    }

    /// `Terminal: Background Host — Start`.
    pub(crate) fn start_host_command(&mut self, cx: &mut Context<Self>) {
        let control = host_control(cx);
        cx.spawn(async move |_this, cx| {
            let note = match control.start().await {
                Ok(()) => notices::host_started(),
                Err(error) => notices::host_start_failed(error),
            };
            cx.update(|cx| notification_center(cx).update(cx, |center, cx| center.push(note, cx)))
                .ok();
        })
        .detach();
    }

    /// Stop the background host with all its sessions and start a fresh one.
    pub(crate) fn restart_host_now(&self, cx: &mut Context<Self>) -> Task<CommandResult> {
        let control = host_control(cx);
        cx.spawn(async move |_, cx| match control.restart().await {
            Ok(()) => {
                cx.update(|cx| {
                    notification_center(cx)
                        .update(cx, |center, cx| center.push(notices::host_restarted(), cx))
                })
                .ok();
                Ok(serde_json::Value::Null)
            }
            Err(error) => Err(CommandError::failed(error)),
        })
    }

    /// The focused pane's hosted session: `(pane, host session id)`.
    fn notify_not_hosted(cx: &mut Context<Self>) {
        notification_center(cx).update(cx, |center, cx| center.push(notices::not_hosted(), cx));
    }

    pub(crate) fn kill_terminal_session(
        &mut self,
        pane: PaneId,
        actor: Actor,
        force: bool,
        reply: DecisionSender,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> CommandResult {
        let Some((host_id, session_id)) = self.panes.terminal(pane).map(|entry| {
            (
                entry.view.read(cx).handle().host_session_id(),
                entry.session_id,
            )
        }) else {
            return Err(CommandError::unavailable("the terminal pane is gone"));
        };
        let target = self
            .close_target_of_pane(pane)
            .ok_or_else(|| CommandError::unavailable("the terminal pane is gone"))?;
        self.check_close_target_for_command(target, cx)?;
        let foreground_job = self.pane_close_ends_foreground_job(pane, cx);
        if foreground_job && actor == Actor::Automation && !force {
            return Err(CommandError::confirmation_required(
                "closing this would lose work; repeat with `force` to close without asking",
            ));
        }
        if foreground_job && actor == Actor::User && !force {
            self.queue_close_for_command(target, reply, window, cx)?;
            return Ok(serde_json::Value::Null);
        }
        if host_id != 0 && !foreground_job {
            self.registry.kill(session_id);
        }
        self.close_target_for_command(target, window, cx)?;
        reply.send(Decision::Confirmed);
        Ok(serde_json::Value::Null)
    }

    /// Run a hosted-session menu action on `pane`.
    pub(crate) fn run_hosted_action(
        &mut self,
        pane: PaneId,
        action: HostedAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // These also apply to panes without a hosted session.
        match action {
            HostedAction::Details => return self.show_host_status(cx),
            HostedAction::ShowHostLog => return self.show_host_log(window, cx),
            HostedAction::ClosePane => return self.close_pane_id(pane, window, cx),
            HostedAction::EditHost => return self.open_hosts_settings(cx),
            HostedAction::ToggleSshLog => return self.toggle_ssh_log(pane, cx),
            _ => {}
        }
        let Some(id) = self
            .panes
            .terminal(pane)
            .map(|e| e.view.read(cx).handle().host_session_id())
        else {
            Self::notify_not_hosted(cx);
            return;
        };
        match action {
            HostedAction::Recover(command) => {
                if command == labonair_terminal::command_ids::START_HOST_NEW_SHELL {
                    self.start_host_new_shell(Some(pane), window, cx);
                } else if command == labonair_terminal::command_ids::RECONNECT_TO_HOST {
                    self.reconnect_pane_to_host(pane, cx);
                } else {
                    self.restart_host_command(cx);
                }
            }
            HostedAction::Kill if id == 0 => self.close_pane_id(pane, window, cx),
            HostedAction::Kill => labonair_commands::dispatch_user(
                cx,
                labonair_terminal::command_ids::KILL_BACKGROUND_SESSION,
                serde_json::json!({"session": id}),
            ),
            HostedAction::ShowInTerminals => cx.emit(crate::WorkspaceEvent::ManageTerminals),
            HostedAction::CopyInfo => {
                let Some(entry) = self.panes.terminal(pane) else {
                    return;
                };
                let handle = entry.view.read(cx).handle().clone();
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
            HostedAction::Details
            | HostedAction::ShowHostLog
            | HostedAction::ClosePane
            | HostedAction::EditHost
            | HostedAction::ToggleSshLog => {}
        }
    }

    fn reconnect_pane_to_host(&mut self, pane: PaneId, cx: &mut Context<Self>) {
        let Some(view) = self.panes.terminal(pane) else {
            Self::notify_not_hosted(cx);
            return;
        };
        let result = view.view.read(cx).handle().reattach();
        labonair_notifications::notify_err("Could not reattach the session", result, cx);
    }

    /// `Terminal: Start Host and New Shell Here`: replace the ended hosted
    /// session of `pane` (default: the focused one) with a new one.
    pub(crate) fn start_host_new_shell(
        &mut self,
        pane: Option<PaneId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = pane
            .or_else(|| self.active_pane(cx).map(|(_, pane)| pane))
            .filter(|pane| {
                self.panes.terminal(*pane).is_some_and(|entry| {
                    matches!(
                        entry.view.read(cx).handle().hosted_link(),
                        HostedLink::HostStopped | HostedLink::SessionLost
                    )
                })
            });
        let Some((pane, tab)) = target.and_then(|pane| Some((pane, self.tab_of_pane(pane)?)))
        else {
            notification_center(cx).update(cx, |center, cx| {
                center.push(notices::session_not_ended(), cx);
            });
            return;
        };
        // Only a stopped host has to be started; a running one just gets a
        // new shell for the lost session (ADR 0004).
        let stopped = self.panes.terminal(pane).is_some_and(|entry| {
            entry.view.read(cx).handle().hosted_link() == HostedLink::HostStopped
        });
        if stopped {
            self.start_host_then_resume(pane, tab, window, cx);
            return;
        }
        self.resume_in_new_shell(pane, tab, window, cx);
    }

    fn resume_in_new_shell(
        &mut self,
        pane: PaneId,
        tab: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A lost server connection must come back first: no session can be
        // created without it. The pane resumes once the server is up.
        if self.session_server_down(cx) {
            self.retry_session_server(cx);
            self.resume.queue(pane);
            cx.notify();
            return;
        }
        self.respawn_terminal_pane(tab, pane, window, cx);
    }

    /// Start the host off the UI thread (it recreates the sessions of its
    /// snapshot, ADR 0008). A pane whose session came back under its own key
    /// has already reattached; any other gets a new shell.
    fn start_host_then_resume(
        &mut self,
        pane: PaneId,
        tab: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let control = host_control(cx);
        cx.spawn_in(window, async move |this, cx| {
            let started = control.start().await;
            this.update_in(cx, |this, window, cx| {
                if let Err(error) = started {
                    notification_center(cx).update(cx, |center, cx| {
                        center.push(notices::host_start_failed(error), cx);
                    });
                    return;
                }
                let still_gone = this.panes.terminal(pane).is_some_and(|entry| {
                    matches!(
                        entry.view.read(cx).handle().hosted_link(),
                        HostedLink::HostStopped | HostedLink::SessionLost
                    )
                });
                if still_gone {
                    this.resume_in_new_shell(pane, tab, window, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Queue a pane whose session the running host no longer has for an
    /// automatic resume (once per loss). Called from the periodic sync.
    pub(crate) fn queue_lost_sessions(&mut self, cx: &App) {
        let lost: Vec<PaneId> = self
            .panes
            .terminals()
            .filter(|(_, e)| e.view.read(cx).handle().hosted_link() == HostedLink::SessionLost)
            .map(|(id, _)| id)
            .collect();
        for (id, record) in self.panes.records_mut() {
            let lost = lost.contains(&id);
            if lost && !record.auto_resumed {
                self.resume.queue(id);
            }
            record.auto_resumed = lost;
        }
    }

    /// Resume the queued panes in a new shell with their scrollback.
    pub(crate) fn resume_lost_sessions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.resume.next_step(self.session_server_down(cx)) {
            ResumeStep::Idle => {}
            // The render after the connection change retries.
            ResumeStep::Reconnect => self.retry_session_server(cx),
            ResumeStep::Resume(panes) => {
                for pane in panes {
                    if let Some(tab) = self.tab_of_pane(pane) {
                        self.respawn_terminal_pane(tab, pane, window, cx);
                    }
                }
            }
        }
    }

    fn toggle_ssh_log(&mut self, pane: PaneId, cx: &mut Context<Self>) {
        let Some(entry) = self.panes.terminal(pane) else {
            return;
        };
        let log = self
            .panes
            .ssh(pane)
            .and_then(|tab| self.ssh_store(cx).read(cx).get(&tab.ssh_id))
            .map(|connection| connection.log.clone())
            .unwrap_or_default();
        entry
            .view
            .update(cx, |view, cx| view.toggle_ssh_log(log, cx));
    }

    /// `Terminal: Background Host — Show Log`.
    pub(crate) fn show_host_log(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let path = host_control(cx).log_path();
        self.open_file(path.to_string_lossy().into_owned(), false, window, cx);
    }

    /// `Terminal: Background Host — Show Status`.
    pub(crate) fn show_host_status(&mut self, cx: &mut Context<Self>) {
        let control = host_control(cx);
        cx.spawn(async move |_this, cx| {
            let note = match control.list().await {
                Ok(sessions) => {
                    let exited = sessions.iter().filter(|s| s.exited).count();
                    notices::host_status(sessions.len(), exited)
                }
                Err(error) => notices::host_status_failed(error),
            };
            cx.update(|cx| notification_center(cx).update(cx, |center, cx| center.push(note, cx)))
                .ok();
        })
        .detach();
    }

    /// `Terminal: Background Host — Remove Exited Sessions`.
    pub(crate) fn remove_exited_background_sessions(&mut self, cx: &mut Context<Self>) {
        let control = host_control(cx);
        cx.spawn(async move |_this, cx| {
            let note = match control.remove_exited().await {
                Ok(()) => notices::exited_removed(),
                Err(error) => notices::exited_remove_failed(error),
            };
            cx.update(|cx| notification_center(cx).update(cx, |center, cx| center.push(note, cx)))
                .ok();
        })
        .detach();
    }

    /// Stop the background host with all its sessions, then quit without
    /// asking. Never blocks the UI thread: the host call has a hard timeout,
    /// and a timeout is logged and the app quits anyway.
    pub fn quit_and_stop_all_sessions(&mut self, cx: &mut Context<Self>) {
        let control = host_control(cx);
        cx.spawn(async move |this, cx| {
            if quit_action(QuitMode::StopAllSessions) == QuitAction::StopAll {
                if let Err(error) = control.stop_all().await {
                    tracing::warn!(%error, "background host not stopped before quit");
                }
            }
            // Commit the last layout and drop the lease (bounded), as a window
            // close does; `cx.quit()` does not run the window-close hook.
            let _ = this.update(cx, |this, cx| this.close_session_server(cx));
            let _ = cx.update(|cx| cx.quit());
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosted_menu_lists_the_host_session_actions() {
        let labels: Vec<_> = hosted_menu_specs().iter().map(|s| s.1).collect();
        assert_eq!(
            labels,
            ["Kill Session", "Show in Terminals", "Copy Session Info"]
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
}
