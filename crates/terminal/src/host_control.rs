// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! [`HostControl`]: the one asynchronous control contract of the detached
//! session host daemon (ADR 0006). Settings, the workspace and the command
//! palette call it; none of them touches the daemon socket directly.
//!
//! Every control method that does socket work is a runtime-agnostic `async fn`:
//! the work runs on its own std thread and the answer comes back through a
//! oneshot channel, so it never blocks the GPUI thread. `status` only reads the
//! shared link state. Socket operations have a hard timeout; a hung daemon
//! yields `Err`, never a hang.

use labonair_terminal_host::link::Link;
use labonair_terminal_host::spawn::{shared_client, shared_handle};
use std::path::PathBuf;
use std::time::Duration;

use crate::HostedSshSession;
use crate::{BackgroundSession, DaemonHost};

/// Hard bound of host I/O calls except [`HostControl::start`] and
/// [`HostControl::restart`]. Reading [`HostControl::status`] is local.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(3);
/// Hard bound of [`HostControl::start`] and [`HostControl::restart`]: stop,
/// kill a hung host, start and wait for the handshake.
pub const RESTART_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Clone)]
pub struct HostControl {
    data_dir: PathBuf,
    /// `detachedScrollbackLines`: the handshake value of the app-wide client.
    scrollback_lines: u32,
}

impl HostControl {
    pub fn new(data_dir: PathBuf, scrollback_lines: u32) -> Self {
        Self {
            data_dir,
            scrollback_lines,
        }
    }

    /// An already running daemon; never starts one.
    fn running(&self) -> Result<DaemonHost, String> {
        DaemonHost::connect(&self.data_dir, self.scrollback_lines, false)
    }

    /// The latest link; starts background supervision without waiting for a connection.
    pub fn link(&self) -> tokio::sync::watch::Receiver<Link> {
        shared_handle(&self.data_dir, self.scrollback_lines).link()
    }

    /// The daemon's log file.
    pub fn log_path(&self) -> PathBuf {
        self.data_dir.join("host").join("host.log")
    }

    /// What the link owner currently knows. Looking for a host happens in its
    /// supervisor, so reading status never waits for a socket handshake.
    pub async fn status(&self) -> Link {
        shared_handle(&self.data_dir, self.scrollback_lines).current_link()
    }

    /// Every session of the running host; empty when there is none.
    pub async fn list(&self) -> Result<Vec<BackgroundSession>, String> {
        let this = self.clone();
        run(CALL_TIMEOUT, move || match this.running() {
            Ok(host) => host.list_sessions(),
            Err(_) => Ok(Vec::new()),
        })
        .await
    }

    /// The SSH sessions of the running host; empty when there is none.
    pub async fn list_ssh(&self) -> Result<Vec<HostedSshSession>, String> {
        let this = self.clone();
        run(CALL_TIMEOUT, move || {
            if this.running().is_err() {
                return Ok(Vec::new());
            }
            let sessions = shared_client(&this.data_dir, this.scrollback_lines, false)?
                .list_ssh_sessions_blocking()?;
            Ok(sessions
                .into_iter()
                .map(|info| HostedSshSession {
                    wire_id: info.session,
                    ssh_id: info.ssh_session_id,
                    host_id: info.host_id,
                    connected: info.connected,
                    pane_tag: info.pane_tag,
                })
                .collect())
        })
        .await
    }

    /// Sensitive OSC 7577 reports owned by a detached local pane.
    pub async fn list_program_resume_reports(
        &self,
        id: u64,
    ) -> Result<Vec<labonair_terminal_core::resume_protocol::ResumeReport>, String> {
        let this = self.clone();
        run(CALL_TIMEOUT, move || {
            this.running()?.list_program_resume_reports(id)
        })
        .await
    }

    /// Delete one private report owned by `owner_pid` in a detached local pane.
    pub async fn clear_program_resume_report(&self, id: u64, owner_pid: u32) -> Result<(), String> {
        let this = self.clone();
        run(CALL_TIMEOUT, move || {
            this.running()?.clear_program_resume_report(id, owner_pid)
        })
        .await
    }

    /// End one session.
    pub async fn kill(&self, id: u64) -> Result<(), String> {
        let this = self.clone();
        run(CALL_TIMEOUT, move || {
            this.running()?.kill_session(id);
            Ok(())
        })
        .await
    }

    /// Acknowledge one exited session so the host forgets it.
    pub async fn ack(&self, id: u64) -> Result<(), String> {
        let this = self.clone();
        run(CALL_TIMEOUT, move || {
            this.running()?.ack_session(id);
            Ok(())
        })
        .await
    }

    /// Acknowledge every exited session.
    pub async fn remove_exited(&self) -> Result<(), String> {
        let this = self.clone();
        run(CALL_TIMEOUT, move || {
            let host = this.running()?;
            for session in host.list_sessions()?.into_iter().filter(|s| s.exited) {
                host.ack_session(session.id);
            }
            Ok(())
        })
        .await
    }

    /// Kill every session and stop the host; it stays stopped.
    pub async fn stop_all(&self) -> Result<(), String> {
        let this = self.clone();
        run(RESTART_TIMEOUT, move || {
            shared_handle(&this.data_dir, this.scrollback_lines).stop()
        })
        .await
    }

    /// Start a host if none runs; a running one is left alone.
    pub async fn start(&self) -> Result<(), String> {
        let this = self.clone();
        run(RESTART_TIMEOUT, move || {
            DaemonHost::connect(&this.data_dir, this.scrollback_lines, true).map(|_| ())
        })
        .await
    }

    /// Stop the host if there is one (ending its sessions, killing a hung
    /// one), then start a fresh one. Callers that must save scrollback do so
    /// before. A newer host is refused with its notice.
    pub async fn restart(&self) -> Result<(), String> {
        let this = self.clone();
        run(RESTART_TIMEOUT, move || {
            shared_handle(&this.data_dir, this.scrollback_lines).restart()
        })
        .await
    }
}

/// Run blocking `work` on its own thread, bounded by `timeout`. The worker is
/// not killable: after a timeout it ends on its own once the client's own
/// socket timeouts fire, and its late result is dropped.
async fn run<T: Send + 'static>(
    timeout: Duration,
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = done_tx.send(work());
        });
        let result = done_rx.recv_timeout(timeout).unwrap_or_else(|_| {
            Err(format!(
                "the background session host did not answer within {} s",
                timeout.as_secs()
            ))
        });
        let _ = tx.send(result);
    });
    rx.await
        .unwrap_or_else(|_| Err("the host control thread ended unexpectedly".into()))
}
