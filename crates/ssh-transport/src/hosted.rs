// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Sessions hosted outside this process (the detached session host).
//!
//! Remote git, snippet runs and the MCP bridge read the in-process session map
//! directly, which cannot see a session the daemon owns. They ask this module
//! first and fall back to their in-process path when it answers `None`. The
//! composition root hands the router to the [`SshState`] those consumers
//! already receive; without one (tests) every lookup is `None`.

use std::sync::{Arc, OnceLock};

use labonair_ssh::{SshHostedAccess, SshSessionId};

use crate::SshState;

pub(crate) type HostedSlot = Arc<OnceLock<Arc<dyn SshHostedAccess>>>;

impl SshState {
    /// Sets the host access of every clone of this state; later calls are
    /// ignored.
    pub fn set_hosted(&self, access: Arc<dyn SshHostedAccess>) {
        let _ = self.1.set(access);
    }

    /// The access, when `session_id` is owned by the detached host.
    pub fn hosted_for(&self, session_id: &str) -> Option<&Arc<dyn SshHostedAccess>> {
        self.1.get().filter(|access| access.is_hosted(session_id))
    }
}

/// Run `command` (with optional stdin) on a hosted session as
/// `(stdout, stderr, exit code)`; `None` when the session is not hosted.
pub async fn try_exec(
    state: &SshState,
    session_id: &str,
    command: String,
    stdin: Option<Vec<u8>>,
) -> Option<Result<(Vec<u8>, Vec<u8>, i32), String>> {
    let access = state.hosted_for(session_id)?;
    let result = access
        .exec(SshSessionId::new(session_id), command, stdin)
        .await;
    Some(result.map(|out| (out.stdout, out.stderr, out.exit_code)))
}

/// Live PTY output of a hosted session (the MCP `agent_tap`).
pub fn agent_tap(
    state: &SshState,
    session_id: &str,
) -> Option<tokio::sync::broadcast::Receiver<String>> {
    state.hosted_for(session_id)?.agent_tap(session_id)
}

/// Type `data` into a hosted session's PTY; `None` when it is not hosted.
pub async fn try_write(
    state: &SshState,
    session_id: &str,
    data: String,
) -> Option<Result<(), String>> {
    let access = state.hosted_for(session_id)?;
    Some(access.write_pty(SshSessionId::new(session_id), data).await)
}
