// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! [`HostControl`]: the one asynchronous control contract of the detached
//! session host daemon (ADR 0025). Settings, the workspace and the command
//! palette call it; none of them touches the daemon socket directly.
//!
//! Every method is a runtime-agnostic `async fn`: the socket work runs on its
//! own std thread and the answer comes back through a oneshot channel, so the
//! future can be awaited on the GPUI executor (which is not a tokio runtime)
//! without ever blocking the UI thread. Every call has a hard overall timeout;
//! a hung daemon yields `Err`, never a hang.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::{BackgroundSession, DaemonHost, HostState};

/// Hard bound of every call except [`HostControl::restart`].
pub const CALL_TIMEOUT: Duration = Duration::from_secs(3);
/// Hard bound of [`HostControl::restart`]: stop (<= 2 s) + retry window + one
/// last start attempt.
pub const RESTART_TIMEOUT: Duration = Duration::from_secs(10);
/// The old host may still hold its socket for a moment: starting is retried.
const RESTART_RETRY: Duration = Duration::from_secs(4);
const RESTART_PAUSE: Duration = Duration::from_millis(250);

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

    /// No reachable host is a state, not an error.
    pub async fn status(&self) -> Result<HostState, String> {
        let this = self.clone();
        run(CALL_TIMEOUT, move || {
            Ok(this.running().map_or(HostState::NotRunning, |h| h.state()))
        })
        .await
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

    /// Kill every session and stop the host. Resolves once the host closed
    /// the connection, or after a short bound.
    pub async fn stop_all(&self) -> Result<(), String> {
        let this = self.clone();
        run(CALL_TIMEOUT, move || {
            this.running()?.shutdown();
            Ok(())
        })
        .await
    }

    /// The one restart: stop the host if there is one (ending its sessions),
    /// then start a fresh one, retrying until a deadline. Callers that must
    /// save scrollback do so before.
    pub async fn restart(&self) -> Result<(), String> {
        let this = self.clone();
        run(RESTART_TIMEOUT, move || {
            restart_loop(
                || {
                    if let Ok(old) = this.running() {
                        old.shutdown();
                    }
                },
                || DaemonHost::connect(&this.data_dir, this.scrollback_lines, true).map(|_| ()),
                RESTART_RETRY,
                RESTART_PAUSE,
            )
        })
        .await
    }
}

fn restart_loop(
    stop: impl FnOnce(),
    mut start: impl FnMut() -> Result<(), String>,
    retry_for: Duration,
    pause: Duration,
) -> Result<(), String> {
    stop();
    let deadline = Instant::now() + retry_for;
    loop {
        match start() {
            Ok(()) => return Ok(()),
            Err(error) if Instant::now() >= deadline => return Err(error),
            Err(_) => std::thread::sleep(pause),
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn restart_stops_first_then_retries_until_the_deadline() {
        let order = Cell::new(0);
        let mut attempts = 0;
        let result = restart_loop(
            || order.set(order.get() + 1),
            || {
                attempts += 1;
                assert_eq!(order.get(), 1, "stopped before the first start");
                if attempts < 3 {
                    Err("socket still held".into())
                } else {
                    Ok(())
                }
            },
            Duration::from_secs(5),
            Duration::ZERO,
        );
        assert_eq!((result, attempts), (Ok(()), 3));

        let mut attempts = 0;
        let result = restart_loop(
            || {},
            || {
                attempts += 1;
                Err("no helper".to_string())
            },
            Duration::ZERO,
            Duration::ZERO,
        );
        assert_eq!((result, attempts), (Err("no helper".to_string()), 1));
    }
}
