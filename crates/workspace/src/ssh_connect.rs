// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! [`SshConnect`]: the workspace's controller for establishing SSH
//! connections. It owns the connection state store, the pending prompt, what a
//! session needs to (re)connect and the loading screen. Panes, tabs, host
//! status and tunnels stay with the workspace, which it reaches through
//! [`SshConnectEvent`].

use std::collections::HashMap;
use std::sync::Arc;

use gpui::prelude::FluentBuilder;
use gpui::{
    div, px, AppContext, ClickEvent, Context, Entity, EventEmitter, FocusHandle,
    InteractiveElement, IntoElement, KeyDownEvent, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window,
};
use labonair_ssh::{
    SshConnectRequest, SshConnectionEvent, SshConnectionService, SshEventSink, SshSessionEvent,
    SshSessionId,
};
use labonair_terminal::RemoteFeed;
use labonair_ui_kit::{ButtonSize, ButtonVariant, Palette, Severity};
use tokio::runtime::Handle as TokioHandle;

use crate::connections_settings;
use crate::ssh_connection::{
    ConnStage, ConnectionKind, ConnectionState, ConnectionStatusStore, StageStatus,
};
use crate::theme::ThemeStore;

pub(crate) enum SshConnectEvent {
    /// A connect failed for a reason no prompt answers.
    Failed {
        host_id: String,
    },
    /// Close the pane that shows `ssh_id`.
    Close {
        ssh_id: String,
    },
    EditHost {
        host_id: String,
    },
    /// Reconnect the SFTP browser of `ssh_id`.
    RetrySftp {
        ssh_id: String,
    },
    /// Restart the background host through its command, then retry `ssh_id`.
    RestartHostThenRetry {
        ssh_id: String,
        is_sftp: bool,
    },
}

/// What one SSH session needs until its pane is gone.
#[derive(Default)]
struct Session {
    /// Host and the remote terminal its output feeds.
    target: Option<(String, RemoteFeed)>,
    /// One-off jump route (`Open SSH via…`), used on every (re)connect of the
    /// session and never persisted.
    route_override: Option<Vec<String>>,
    /// Typed verbatim once connected.
    input: Option<String>,
    /// Run as a command once connected.
    command: Option<String>,
}

pub(crate) struct SshConnect {
    ssh: Arc<dyn SshConnectionService>,
    tokio: TokioHandle,
    theme: Entity<ThemeStore>,
    /// Per-session state machine, stage progress and live log.
    store: Entity<ConnectionStatusStore>,
    sessions: HashMap<String, Session>,
    prompt: Option<SshPrompt>,
    log_open: bool,
    focus: FocusHandle,
}

impl EventEmitter<SshConnectEvent> for SshConnect {}

impl SshConnect {
    pub(crate) fn new(
        ssh: Arc<dyn SshConnectionService>,
        tokio: TokioHandle,
        theme: Entity<ThemeStore>,
        cx: &mut Context<Self>,
    ) -> Self {
        let store = cx.new(|_| ConnectionStatusStore::new());
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        Self {
            ssh,
            tokio,
            theme,
            store,
            sessions: HashMap::new(),
            prompt: None,
            log_open: false,
            focus: cx.focus_handle(),
        }
    }

    pub(crate) fn store(&self) -> Entity<ConnectionStatusStore> {
        self.store.clone()
    }

    pub(crate) fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    pub(crate) fn has_prompt(&self) -> bool {
        self.prompt.is_some()
    }

    pub(crate) fn set_target(&mut self, ssh_id: &str, host_id: String, feed: RemoteFeed) {
        self.sessions.entry(ssh_id.to_string()).or_default().target = Some((host_id, feed));
    }

    pub(crate) fn set_route_override(&mut self, ssh_id: &str, route: Vec<String>) {
        self.sessions
            .entry(ssh_id.to_string())
            .or_default()
            .route_override = Some(route);
    }

    pub(crate) fn type_when_connected(&mut self, ssh_id: &str, input: String) {
        self.sessions.entry(ssh_id.to_string()).or_default().input = Some(input);
    }

    pub(crate) fn run_when_connected(&mut self, ssh_id: &str, command: String) {
        self.sessions.entry(ssh_id.to_string()).or_default().command = Some(command);
    }

    /// What was waiting for the connection of `ssh_id`, in typing order.
    pub(crate) fn take_queued_input(&mut self, ssh_id: &str) -> Vec<String> {
        let Some(session) = self.sessions.get_mut(ssh_id) else {
            return Vec::new();
        };
        let command = session
            .command
            .take()
            .map(|command| format!("{}\n", command.trim_end()));
        session.input.take().into_iter().chain(command).collect()
    }

    /// The pane of `ssh_id` is gone.
    pub(crate) fn forget(&mut self, ssh_id: &str, cx: &mut Context<Self>) {
        self.sessions.remove(ssh_id);
        self.store.update(cx, |s, cx| s.remove(ssh_id, cx));
        if self.prompt.as_ref().is_some_and(|p| p.ssh_id() == ssh_id) {
            self.prompt = None;
        }
    }

    fn target(&self, ssh_id: &str) -> Option<(String, RemoteFeed)> {
        self.sessions.get(ssh_id)?.target.clone()
    }

    /// Retry a failed SSH terminal or SFTP connection (Retry button / Enter).
    pub(crate) fn retry(&mut self, ssh_id: &str, is_sftp: bool, cx: &mut Context<Self>) {
        self.prompt = None;
        if is_sftp {
            self.store.update(cx, |s, cx| s.resume(ssh_id, cx));
            cx.emit(SshConnectEvent::RetrySftp {
                ssh_id: ssh_id.to_string(),
            });
        } else {
            self.retry_terminal(ssh_id, None, None, cx);
        }
    }

    fn retry_terminal(
        &mut self,
        ssh_id: &str,
        passphrase: Option<String>,
        password: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.target(ssh_id).is_none() {
            return;
        }
        self.store.update(cx, |s, cx| s.resume(ssh_id, cx));
        self.connect(ssh_id.to_string(), passphrase, password, cx);
    }

    /// (Re)run `ssh_connect` for `ssh_id`, streaming remote output into `feed`.
    pub(crate) fn connect(
        &self,
        ssh_id: String,
        passphrase: Option<String>,
        password: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some((host_id, feed)) = self.target(&ssh_id) else {
            return;
        };
        let ssh = self.ssh.clone();
        let event_sink = Arc::new(FeedSink(feed));
        let connect_id = ssh_id.clone();
        let route_override = self
            .sessions
            .get(&ssh_id)
            .and_then(|session| session.route_override.clone());
        let conns = connections_settings(cx);
        let (connect_timeout_secs, keepalive_interval_secs, keepalive_max_failures) = (
            conns.connect_timeout_secs(),
            conns.keepalive_interval_secs(),
            conns.keepalive_max_failures(),
        );
        let jh = self.tokio.spawn(async move {
            ssh.connect(
                SshConnectRequest {
                    session_id: SshSessionId::new(connect_id),
                    host_id,
                    passphrase,
                    password,
                    initial_cols: Some(80),
                    initial_rows: Some(24),
                    blocks: false,
                    connect_timeout_secs: Some(connect_timeout_secs),
                    keepalive_interval_secs: Some(keepalive_interval_secs),
                    keepalive_max_failures: Some(keepalive_max_failures),
                    route_override,
                    auth_sock: None,
                },
                event_sink,
            )
            .await
            .map_err(|e| e.to_string())
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Err(err)) = jh.await {
                let low = err.to_lowercase();
                let expected_prompt = low.contains("passphrase")
                    || low.contains("auth")
                    || low.contains("trust")
                    || low.contains("host key");
                if !expected_prompt {
                    let _ = this.update(cx, |this, cx| {
                        // The error screen owns this failure (ADR 0004); no toast.
                        this.store
                            .update(cx, |s, cx| s.set_error(&ssh_id, err.clone(), cx));
                        if let Some((host_id, _)) = this.target(&ssh_id) {
                            cx.emit(SshConnectEvent::Failed { host_id });
                        }
                        cx.notify();
                    });
                }
            }
        })
        .detach();
    }

    /// Apply a connection event to the store, the log and the pending prompt.
    pub(crate) fn handle_event(&mut self, ev: SshConnectionEvent, cx: &mut Context<Self>) {
        match ev {
            SshConnectionEvent::ConnectLog {
                session_id,
                message,
            } => {
                self.store
                    .update(cx, |s, cx| s.push_log(&session_id, &message, cx));
            }
            SshConnectionEvent::KnownHostsWarning {
                session_id,
                prompt_request_id,
                fingerprint,
                sha256,
                host,
                is_mismatch,
            } => {
                let session_id = labonair_ssh::split_hop_session_id(&session_id)
                    .0
                    .to_string();
                self.store.update(cx, |s, cx| {
                    s.set_trust(&session_id, fingerprint.clone(), sha256, is_mismatch, cx)
                });
                let _ = (host, fingerprint, is_mismatch);
                self.prompt = Some(SshPrompt::Trust {
                    ssh_id: session_id,
                    prompt_request_id,
                });
            }
            SshConnectionEvent::AuthRequired {
                session_id,
                prompt_message,
                is_2fa,
            } => {
                let session_id = labonair_ssh::split_hop_session_id(&session_id)
                    .0
                    .to_string();
                self.store.update(cx, |s, cx| {
                    s.set_auth_prompt(&session_id, prompt_message.clone(), is_2fa, cx)
                });
                self.prompt = Some(SshPrompt::Password {
                    ssh_id: session_id,
                    buffer: String::new(),
                });
            }
            SshConnectionEvent::PassphraseRequired { session_id } => {
                let session_id = labonair_ssh::split_hop_session_id(&session_id)
                    .0
                    .to_string();
                self.store
                    .update(cx, |s, cx| s.set_passphrase(&session_id, cx));
                self.prompt = Some(SshPrompt::Passphrase {
                    ssh_id: session_id,
                    buffer: String::new(),
                });
            }
            SshConnectionEvent::SessionEstablished { session_id, .. } => {
                self.store.update(cx, |s, cx| {
                    s.set_state(&session_id, ConnectionState::Connected, cx)
                });
                if self.prompt.as_ref().map(|p| p.ssh_id()) == Some(session_id.as_str()) {
                    self.prompt = None;
                }
            }
            SshConnectionEvent::HopPrompt {
                session_id,
                pending,
            } => {
                let ssh_id = labonair_ssh::split_hop_session_id(&session_id)
                    .0
                    .to_string();
                let title = |what: &str| hop_title(pending.hop.as_ref(), what);
                match &pending.kind {
                    labonair_ssh::PromptKind::HostKey {
                        host,
                        fingerprint,
                        sha256,
                        is_mismatch,
                    } => {
                        let (fp, mm) = (fingerprint.clone(), *is_mismatch);
                        let sha = sha256.clone();
                        let line = title(&format!("host key for {host}"));
                        self.store.update(cx, |s, cx| {
                            s.set_trust(&ssh_id, fp, sha, mm, cx);
                            s.push_log(&ssh_id, &line, cx);
                        });
                    }
                    labonair_ssh::PromptKind::Password => {
                        let msg = title("password required");
                        self.store
                            .update(cx, |s, cx| s.set_auth_prompt(&ssh_id, msg, false, cx));
                    }
                    labonair_ssh::PromptKind::Passphrase => {
                        let msg = title("key passphrase required");
                        self.store.update(cx, |s, cx| {
                            s.set_auth_prompt(&ssh_id, msg, false, cx);
                            s.set_passphrase(&ssh_id, cx);
                        });
                    }
                }
                self.prompt = Some(SshPrompt::Hop {
                    ssh_id,
                    pending,
                    buffer: String::new(),
                });
            }
            SshConnectionEvent::ConnectionLost { session_id } => {
                let known = self.store.read(cx).get(&session_id).is_some();
                if let Some((_, feed)) = self.target(&session_id) {
                    feed.mark_disconnected();
                }
                // Only surface the error screen if the connection never reached
                // the shell — a drop after `Connected` belongs in the terminal.
                if known {
                    self.store.update(cx, |s, cx| {
                        let was_connected = s
                            .get(&session_id)
                            .map(|e| e.state == ConnectionState::Connected)
                            .unwrap_or(false);
                        if !was_connected {
                            s.set_error(
                                &session_id,
                                "Connection lost before the session was ready.",
                                cx,
                            );
                        }
                    });
                }
            }
        }
        cx.notify();
    }

    pub(crate) fn submit_prompt(&mut self, cx: &mut Context<Self>) {
        let Some(prompt) = self.prompt.take() else {
            return;
        };
        match prompt {
            SshPrompt::Trust {
                ssh_id,
                prompt_request_id,
            } => {
                self.store.update(cx, |s, cx| s.resume(&ssh_id, cx));
                let ssh = self.ssh.clone();
                self.tokio.spawn(async move {
                    let _ = ssh
                        .trust_host(SshSessionId::new(ssh_id), prompt_request_id, true)
                        .await;
                });
            }
            SshPrompt::Password { ssh_id, buffer, .. } => {
                self.retry_terminal(&ssh_id, None, Some(buffer), cx);
            }
            SshPrompt::Passphrase { ssh_id, buffer } => {
                self.retry_terminal(&ssh_id, Some(buffer), None, cx);
            }
            SshPrompt::Hop {
                ssh_id,
                pending,
                buffer,
            } => {
                self.store.update(cx, |s, cx| s.resume(&ssh_id, cx));
                self.answer_hop(ssh_id, pending, buffer, true);
            }
        }
        cx.notify();
    }

    fn answer_hop(
        &self,
        ssh_id: String,
        pending: labonair_ssh::PendingPrompt,
        buffer: String,
        submit: bool,
    ) {
        let answer = hop_answer(&pending.kind, buffer, submit);
        let ssh = self.ssh.clone();
        self.tokio.spawn(async move {
            let _ = ssh
                .answer_prompt(SshSessionId::new(ssh_id), pending.request_id, answer)
                .await;
        });
    }

    fn cancel_prompt(&mut self, cx: &mut Context<Self>) {
        match self.prompt.take() {
            Some(SshPrompt::Hop {
                ssh_id,
                pending,
                buffer,
            }) => {
                self.store.update(cx, |s, cx| {
                    s.set_error(&ssh_id, "Jump host prompt cancelled.", cx)
                });
                self.answer_hop(ssh_id, pending, buffer, false);
            }
            Some(SshPrompt::Trust {
                ssh_id,
                prompt_request_id,
            }) => {
                self.store.update(cx, |s, cx| {
                    s.set_error(&ssh_id, "Host key was not trusted.", cx)
                });
                let ssh = self.ssh.clone();
                self.tokio.spawn(async move {
                    let _ = ssh
                        .trust_host(SshSessionId::new(ssh_id), prompt_request_id, false)
                        .await;
                });
            }
            Some(SshPrompt::Password { ssh_id, .. } | SshPrompt::Passphrase { ssh_id, .. }) => {
                self.store.update(cx, |s, cx| {
                    s.set_error(&ssh_id, "Authentication cancelled.", cx)
                });
            }
            None => {}
        }
        cx.notify();
    }

    pub(crate) fn on_prompt_key(
        &mut self,
        ev: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &ev.keystroke;
        match ks.key.as_str() {
            "escape" => self.cancel_prompt(cx),
            "enter" => self.submit_prompt(cx),
            "backspace" => {
                if let Some(buffer) = self.prompt.as_mut().and_then(|p| p.buffer_mut()) {
                    buffer.pop();
                }
            }
            key => {
                if ks.modifiers.platform || ks.modifiers.control || ks.modifiers.alt {
                    return;
                }
                let ch = ks
                    .key_char
                    .clone()
                    .filter(|s| !s.is_empty() && !s.chars().any(|c| c.is_control()))
                    .or_else(|| (key.chars().count() == 1).then(|| key.to_string()));
                if let (Some(ch), Some(buffer)) =
                    (ch, self.prompt.as_mut().and_then(|p| p.buffer_mut()))
                {
                    buffer.push_str(&ch);
                }
            }
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Full-pane connecting screen shown in the pane body until the session is
    /// established: stage progress, live log and the state-specific card.
    pub(crate) fn screen(
        &mut self,
        entry: crate::ssh_connection::ConnectionEntry,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let theme = self.theme.read(cx);
        let (bg, fg, border, muted) = (
            theme.background(),
            theme.foreground(),
            theme.border(),
            theme.muted_foreground(),
        );
        let c = Palette::from_theme(theme);
        let severity = match entry.state {
            ConnectionState::Error => Severity::Error,
            ConnectionState::WaitingTrust if entry.trust_mismatch => Severity::Error,
            ConnectionState::WaitingTrust => Severity::Warning,
            ConnectionState::Connected => Severity::Success,
            _ => Severity::Info,
        };
        let failed = entry.state == ConnectionState::Error;
        let ssh_id = entry.session_id.clone();
        let key_ssh_id = ssh_id.clone();
        let is_sftp = matches!(entry.kind, ConnectionKind::Sftp);

        let stage_count = ConnStage::ORDER.len();
        let stages =
            div()
                .flex()
                .items_center()
                .gap_2()
                .children(ConnStage::ORDER.iter().enumerate().map(|(i, &stage)| {
                    let status = entry.stage_status(stage);
                    // Done = success, in progress = info, the stage a failed
                    // connection stopped at = error.
                    let active_color = if failed { c.error } else { c.info };
                    let (dot_bg, dot_fg, txt) = match status {
                        StageStatus::Done => (c.success, bg, c.success),
                        StageStatus::Active => (active_color.opacity(0.2), active_color, fg),
                        StageStatus::Pending => (gpui::transparent_black(), muted, muted),
                    };
                    let ring = match status {
                        StageStatus::Done => c.success,
                        StageStatus::Active => active_color,
                        StageStatus::Pending => border,
                    };
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .size(px(18.0))
                                .rounded_full()
                                .border_1()
                                .border_color(ring)
                                .bg(dot_bg)
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(labonair_ui_kit::ui_text(cx, 10.0))
                                .text_color(dot_fg)
                                .child(if status == StageStatus::Done {
                                    "\u{2713}".to_string()
                                } else {
                                    (i + 1).to_string()
                                }),
                        )
                        .child(
                            div()
                                .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                                .text_color(txt)
                                .child(SharedString::from(stage.label(entry.kind))),
                        )
                        .when(i + 1 < stage_count, |d| {
                            d.child(div().w(px(16.0)).h(px(1.0)).bg(border))
                        })
                }));

        let is_prompt = matches!(
            entry.state,
            ConnectionState::WaitingAuth
                | ConnectionState::WaitingPassphrase
                | ConnectionState::QuickConnectPassword
        );
        let buffer_dots = self
            .prompt
            .as_ref()
            .and_then(|p| p.buffer_len())
            .map(|n| "\u{2022}".repeat(n))
            .unwrap_or_default();

        let (card_title, card_body): (String, String) = match &entry.state {
            ConnectionState::Error => {
                let (title, hint) =
                    crate::ssh_connection::classify_error(entry.error.as_deref().unwrap_or(""));
                (title.to_string(), hint.to_string())
            }
            ConnectionState::WaitingTrust => (
                if entry.trust_mismatch {
                    "Host key CHANGED".to_string()
                } else {
                    "Unknown host key".to_string()
                },
                format!(
                    "{}MD5: {}\n\n{}",
                    entry
                        .trust_sha256
                        .as_deref()
                        .map(|s| format!("{s}\n"))
                        .unwrap_or_default(),
                    entry.trust_fingerprint.as_deref().unwrap_or("(unknown)"),
                    if entry.trust_mismatch {
                        "The key differs from the one on record. Only continue if you know why."
                    } else {
                        "This host is not yet in known_hosts."
                    }
                ),
            ),
            ConnectionState::WaitingAuth => (
                if entry.is_2fa {
                    "Two-factor code required".to_string()
                } else {
                    "Password required".to_string()
                },
                format!(
                    "{}\n{}",
                    entry
                        .prompt_message
                        .as_deref()
                        .unwrap_or("Enter your password"),
                    buffer_dots
                ),
            ),
            ConnectionState::WaitingPassphrase | ConnectionState::QuickConnectPassword => (
                "Key passphrase".to_string(),
                format!("Enter the passphrase for the private key.\n{buffer_dots}"),
            ),
            _ => (
                format!("Connecting to {}\u{2026}", entry.host_label),
                "Negotiating a secure channel.".to_string(),
            ),
        };

        let card_title = match &self.prompt {
            Some(SshPrompt::Hop { pending, .. })
                if is_prompt || entry.state == ConnectionState::WaitingTrust =>
            {
                hop_title(pending.hop.as_ref(), &card_title)
            }
            _ => card_title,
        };

        // Only an older host can be restarted; a newer server needs an app
        // update (ADR 0006).
        let host_incompatible = entry
            .error
            .as_deref()
            .and_then(labonair_terminal::SkewDirection::from_text)
            .is_some_and(|direction| direction.can_restart());
        let mut actions = div().flex().gap_2().justify_end().pt_1();
        match entry.state {
            ConnectionState::Error => {
                actions = actions
                    .child(
                        loading_btn("ssh-l-close", "Close", c, false).on_click(cx.listener({
                            let ssh_id = ssh_id.clone();
                            move |_, _: &ClickEvent, _w, cx| {
                                cx.emit(SshConnectEvent::Close {
                                    ssh_id: ssh_id.clone(),
                                })
                            }
                        })),
                    )
                    .child(
                        loading_btn("ssh-l-edit", "Edit Host", c, false).on_click(cx.listener({
                            let host_id = entry.host_id.clone();
                            move |_, _: &ClickEvent, _w, cx| {
                                cx.emit(SshConnectEvent::EditHost {
                                    host_id: host_id.clone(),
                                })
                            }
                        })),
                    )
                    .when(host_incompatible, |d| {
                        let ssh_id = ssh_id.clone();
                        d.child(
                            loading_btn("ssh-l-restart-host", "Restart host", c, false).on_click(
                                cx.listener(move |_, _: &ClickEvent, _w, cx| {
                                    cx.emit(SshConnectEvent::RestartHostThenRetry {
                                        ssh_id: ssh_id.clone(),
                                        is_sftp,
                                    })
                                }),
                            ),
                        )
                    })
                    .child(
                        loading_btn("ssh-l-retry", "Retry", c, true).on_click(cx.listener(
                            move |this, _: &ClickEvent, _w, cx| this.retry(&ssh_id, is_sftp, cx),
                        )),
                    );
            }
            ConnectionState::WaitingTrust => {
                actions = actions
                    .child(loading_btn("ssh-l-abort", "Abort", c, false).on_click(
                        cx.listener(|this, _: &ClickEvent, _w, cx| this.cancel_prompt(cx)),
                    ))
                    .child(
                        loading_btn(
                            "ssh-l-trust",
                            if entry.trust_mismatch {
                                "Accept anyway"
                            } else {
                                "Trust & Connect"
                            },
                            c,
                            true,
                        )
                        .on_click(
                            cx.listener(|this, _: &ClickEvent, _w, cx| this.submit_prompt(cx)),
                        ),
                    );
            }
            _ if is_prompt => {
                actions = actions
                    .child(loading_btn("ssh-l-cancel", "Cancel", c, false).on_click(
                        cx.listener(|this, _: &ClickEvent, _w, cx| this.cancel_prompt(cx)),
                    ))
                    .child(loading_btn("ssh-l-submit", "Submit", c, true).on_click(
                        cx.listener(|this, _: &ClickEvent, _w, cx| this.submit_prompt(cx)),
                    ));
            }
            _ => {
                actions = actions.child(loading_btn("ssh-l-cancel2", "Cancel", c, false).on_click(
                    cx.listener(move |this, _: &ClickEvent, _w, cx| {
                        this.store
                            .update(cx, |s, cx| s.set_error(&ssh_id, "Cancelled by user.", cx));
                    }),
                ));
            }
        }

        // The raw error text, kept verbatim in a monospace block so the user
        // can read or copy it (the title/hint only summarise it).
        let error_detail = entry.error.clone().filter(|_| failed).map(|e| {
            div()
                .w_full()
                .p_2()
                .rounded_md()
                .bg(c.error.opacity(0.08))
                .font(labonair_ui_kit::code_font(cx))
                .text_size(labonair_ui_kit::ui_text(cx, 11.0))
                .text_color(fg)
                .whitespace_normal()
                .child(SharedString::from(e))
        });

        let log_open = self.log_open;
        let log_header =
            labonair_ui_kit::button("ssh-l-log-toggle", c, ButtonVariant::Subtle, ButtonSize::Xs)
                .child(if log_open {
                    "Hide connection log"
                } else {
                    "Show connection log"
                })
                .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                    this.log_open = !this.log_open;
                    cx.notify();
                }));
        let log_body = log_open.then(|| {
            div()
                .id("ssh-connect-log")
                .flex()
                .flex_col()
                .gap_0p5()
                .w_full()
                .max_h(px(180.0))
                .overflow_y_scroll()
                .p_2()
                .rounded_md()
                .bg(c.card)
                .border_1()
                .border_color(border)
                .font(labonair_ui_kit::code_font(cx))
                .text_size(labonair_ui_kit::ui_text(cx, 11.0))
                .text_color(muted)
                .children(if entry.log.is_empty() {
                    vec![div()
                        .child("Waiting for the backend\u{2026}")
                        .into_any_element()]
                } else {
                    entry
                        .log
                        .iter()
                        .map(|l| {
                            div()
                                .child(SharedString::from(l.clone()))
                                .into_any_element()
                        })
                        .collect()
                })
                .into_any_element()
        });

        let jump_badge = (!entry.route.is_empty()).then(|| {
            let j = entry.route.join(" \u{203a} ");
            div()
                .px_2()
                .py_0p5()
                .rounded_md()
                .border_1()
                .border_color(border)
                .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                .text_color(muted)
                .child(SharedString::from(format!("via {j}")))
        });

        let hop_line = entry
            .current_hop
            .as_ref()
            .filter(|_| entry.state == ConnectionState::Connecting)
            .map(|(i, n, label)| {
                div()
                    .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                    .text_color(muted)
                    .child(SharedString::from(format!("Hop {i}/{n}: {label}")))
            });

        // ADR 0004: the shared problem screen, no hand-built card.
        let notice = labonair_ui_kit::state_screen(severity, c, SharedString::from(card_title))
            .background(bg)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .text_color(fg)
                            .child(SharedString::from(entry.host_label.clone())),
                    )
                    .children(jump_badge),
            )
            .child(stages)
            .children(hop_line)
            .child(
                div()
                    .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                    .text_color(muted)
                    .whitespace_normal()
                    .child(SharedString::from(card_body)),
            )
            .children(error_detail)
            .action(actions)
            .log(log_header, log_body);

        div()
            .relative()
            .size_full()
            .track_focus(&self.focus)
            .key_context("SshPrompt")
            .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
                if failed && this.prompt.is_none() && ev.keystroke.key == "enter" {
                    this.retry(&key_ssh_id, is_sftp, cx);
                } else {
                    this.on_prompt_key(ev, window, cx);
                }
            }))
            .child(notice)
            .into_any_element()
    }
}

struct FeedSink(RemoteFeed);

impl SshEventSink for FeedSink {
    fn send(&self, event: SshSessionEvent) -> Result<(), String> {
        match event {
            SshSessionEvent::Output { data } => {
                self.0.feed(data.as_bytes());
                Ok(())
            }
        }
    }
}

/// Small action button for the SSH loading screen: the shared `button()`
/// primitive — `Action` for the primary choice, `Outlined` otherwise. Callers
/// add `.on_click(..)`.
fn loading_btn(
    id: &'static str,
    label: impl Into<gpui::SharedString>,
    c: Palette,
    primary: bool,
) -> gpui::Stateful<gpui::Div> {
    let variant = if primary {
        ButtonVariant::Action
    } else {
        ButtonVariant::Outlined
    };
    labonair_ui_kit::button(id, c, variant, ButtonSize::Xs).child(label.into())
}

/// A blocking prompt raised mid-connect by the SSH backend.
enum SshPrompt {
    Trust {
        ssh_id: String,
        prompt_request_id: Option<labonair_ssh::PromptRequestId>,
    },
    Password {
        ssh_id: String,
        buffer: String,
    },
    Passphrase {
        ssh_id: String,
        buffer: String,
    },
    /// Prompt raised by a jump hop; answered via `answer_prompt`.
    Hop {
        ssh_id: String,
        pending: labonair_ssh::PendingPrompt,
        buffer: String,
    },
}

impl SshPrompt {
    fn ssh_id(&self) -> &str {
        match self {
            SshPrompt::Trust { ssh_id, .. }
            | SshPrompt::Password { ssh_id, .. }
            | SshPrompt::Passphrase { ssh_id, .. }
            | SshPrompt::Hop { ssh_id, .. } => ssh_id,
        }
    }

    /// Text buffer for secret prompts (None for trust prompts).
    fn buffer_mut(&mut self) -> Option<&mut String> {
        match self {
            SshPrompt::Password { buffer, .. } | SshPrompt::Passphrase { buffer, .. } => {
                Some(buffer)
            }
            SshPrompt::Hop {
                pending, buffer, ..
            } if !matches!(pending.kind, labonair_ssh::PromptKind::HostKey { .. }) => Some(buffer),
            _ => None,
        }
    }

    fn buffer_len(&self) -> Option<usize> {
        match self {
            SshPrompt::Password { buffer, .. } | SshPrompt::Passphrase { buffer, .. } => {
                Some(buffer.chars().count())
            }
            SshPrompt::Hop {
                pending, buffer, ..
            } if !matches!(pending.kind, labonair_ssh::PromptKind::HostKey { .. }) => {
                Some(buffer.chars().count())
            }
            _ => None,
        }
    }
}

/// Card title for a hop prompt: `Hop {index}/{total}: {label}: {what}`.
fn hop_title(hop: Option<&labonair_ssh::HopInfo>, what: &str) -> String {
    match hop {
        Some(h) => format!("Hop {}/{}: {}: {what}", h.index, h.total, h.label),
        None => what.to_string(),
    }
}

/// Builds the answer for a hop prompt; `submit == false` is Esc/Reject.
fn hop_answer(
    kind: &labonair_ssh::PromptKind,
    buffer: String,
    submit: bool,
) -> labonair_ssh::PromptAnswer {
    use labonair_ssh::{PromptAnswer, PromptKind};
    match kind {
        PromptKind::HostKey { .. } => PromptAnswer::Trust(submit),
        _ => PromptAnswer::Secret(submit.then_some(buffer)),
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn hop_title_and_answers() {
        use labonair_ssh::{HopInfo, PromptAnswer, PromptKind};
        let hop = HopInfo {
            index: 2,
            total: 3,
            label: "bastion".into(),
        };
        assert_eq!(
            super::hop_title(Some(&hop), "Password required"),
            "Hop 2/3: bastion: Password required"
        );
        assert_eq!(super::hop_title(None, "x"), "x");
        let hk = PromptKind::HostKey {
            host: "h".into(),
            fingerprint: "f".into(),
            sha256: None,
            is_mismatch: false,
        };
        assert_eq!(
            super::hop_answer(&hk, String::new(), true),
            PromptAnswer::Trust(true)
        );
        assert_eq!(
            super::hop_answer(&hk, String::new(), false),
            PromptAnswer::Trust(false)
        );
        assert_eq!(
            super::hop_answer(&PromptKind::Password, "pw".into(), true),
            PromptAnswer::Secret(Some("pw".into()))
        );
        assert_eq!(
            super::hop_answer(&PromptKind::Passphrase, "pw".into(), false),
            PromptAnswer::Secret(None)
        );
    }
}
