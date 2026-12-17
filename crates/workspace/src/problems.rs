// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Transient problem specs of this crate (ADR 0004).

use labonair_problems::transient;

transient!(
    AI_AGENT_BRIDGE_FAILED_TO_START,
    "workspace.ai_agent_bridge_failed_to_start",
    Error,
    "AI Agent Bridge failed to start",
    ""
);
transient!(
    BACKGROUND_HOST,
    "workspace.background_host",
    Error,
    "Background host",
    ""
);
transient!(
    BACKGROUND_HOST_NOT_RESTARTED,
    "workspace.background_host_not_restarted",
    Warning,
    "Background host not restarted",
    ""
);
transient!(
    BACKGROUND_HOST_RESTART_FAILED,
    "workspace.background_host_restart_failed",
    Error,
    "Background host restart failed",
    ""
);
transient!(
    BACKGROUND_HOST_START_FAILED,
    "workspace.background_host_start_failed",
    Error,
    "Background host start failed",
    ""
);
transient!(
    BACKGROUND_SESSION_HOST_UNAVAILABLE,
    "workspace.background_session_host_unavailable",
    Error,
    "Background session host unavailable",
    ""
);
transient!(
    COULD_NOT_OPEN_BACKGROUND_SESSION,
    "workspace.could_not_open_background_session",
    Error,
    "Could not open background session",
    ""
);
transient!(
    COULD_NOT_REMOVE_EXITED_SESSIONS,
    "workspace.could_not_remove_exited_sessions",
    Error,
    "Could not remove exited sessions",
    ""
);
transient!(
    PORT_FORWARD_FAILED,
    "workspace.port_forward_failed",
    Error,
    "Port forward failed",
    ""
);
transient!(
    PORT_FORWARD_LOST,
    "workspace.port_forward_lost",
    Error,
    "Port forward lost",
    ""
);
transient!(
    PORT_FORWARD_NEEDS_INPUT,
    "workspace.port_forward_needs_input",
    Warning,
    "Port forward needs input",
    ""
);
transient!(
    PROJECT_SEARCH_FAILED,
    "workspace.project_search_failed",
    Error,
    "Project search failed",
    ""
);
transient!(
    SESSION_NOT_SAVED,
    "workspace.session_not_saved",
    Warning,
    "Session not saved",
    ""
);
transient!(
    SOME_SHARED_TABS_COULD_NOT_BE_OPENED,
    "workspace.some_shared_tabs_could_not_be_opened",
    Warning,
    "Some shared tabs could not be opened",
    ""
);
transient!(
    WORKSPACE_CHANGED_ELSEWHERE,
    "workspace.workspace_changed_elsewhere",
    Warning,
    "Workspace changed elsewhere",
    ""
);
transient!(
    OPERATION_FAILED,
    "workspace.operation_failed",
    Error,
    "Operation failed",
    ""
);
transient!(
    OPERATION_WARNING,
    "workspace.operation_warning",
    Warning,
    "Warning",
    ""
);
transient!(
    AGENT_ERROR,
    "workspace.agent_error",
    Error,
    "Agent reported an error",
    ""
);

// Blocking problems: the surface shows the problem screen (ADR 0004).
use labonair_problems::{ActionSpec, Disposition, ProblemSpec, Severity};

macro_rules! blocking {
    ($name:ident, $id:literal, $sev:ident, $title:expr, $detail:expr) => {
        pub(crate) static $name: ProblemSpec = ProblemSpec {
            id: $id,
            severity: Severity::$sev,
            disposition: Disposition::Blocking,
            title: $title,
            detail: $detail,
            actions: &[] as &[ActionSpec],
            has_log: true,
        };
    };
}

blocking!(
    SSH_LOST,
    "ssh.lost",
    Error,
    "SSH connection lost",
    "Press Enter to reconnect, \u{2318}W to close this tab."
);
blocking!(
    SSH_CLOSED,
    "ssh.closed",
    Error,
    "SSH connection closed",
    "Press Enter to reconnect, \u{2318}W to close this tab."
);
blocking!(
    SERVER_STOPPED,
    "server.stopped",
    Warning,
    "Labonair Server Is Stopped",
    "Start the local Labonair server to list and create sessions."
);
blocking!(
    SSH_CONNECTING,
    "ssh.connecting",
    Info,
    "Connecting",
    "Negotiating a secure channel."
);
blocking!(
    SSH_CONNECT_FAILED,
    "ssh.connect_failed",
    Error,
    "SSH connection failed",
    "The SSH session could not be established."
);

use crate::ssh_connection::{ConnectionEntry, ConnectionState};
use labonair_problems::Subject;

/// Mirror what a terminal pane shows into the registry (ADR 0004).
pub(crate) fn sync_pane(pane: u64, problem: Option<(&'static ProblemSpec, Option<String>)>) {
    let subject = Subject::Pane(pane);
    labonair_problems::resolve_subject(&subject);
    if let Some((spec, detail)) = problem {
        labonair_problems::raise(spec, subject, detail);
    }
}

/// Mirror the SSH connect state of a pane into the registry.
pub(crate) fn sync_ssh_connect(pane: u64, entry: Option<&ConnectionEntry>) {
    let subject = Subject::Tab(pane);
    labonair_problems::resolve_subject(&subject);
    let Some(entry) = entry.filter(|e| e.state.is_blocking()) else {
        return;
    };
    if entry.state == ConnectionState::Error {
        labonair_problems::raise(&SSH_CONNECT_FAILED, subject, entry.error.clone());
    } else {
        labonair_problems::raise(&SSH_CONNECTING, subject, None);
    }
}

/// Mirror the session server state into the registry.
pub(crate) fn sync_server(down: bool, reason: Option<String>) {
    if down {
        labonair_problems::raise(&SERVER_STOPPED, Subject::App, reason);
    } else {
        labonair_problems::resolve(&SERVER_STOPPED, &Subject::App);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pane_problem_is_mirrored_and_cleared() {
        sync_pane(9001, Some((&SSH_LOST, Some("reset".into()))));
        let p = labonair_problems::blocking_for(&Subject::Pane(9001)).unwrap();
        assert_eq!(p.spec.id, "ssh.lost");
        assert_eq!(p.detail_text(), "reset");
        sync_pane(9001, None);
        assert!(labonair_problems::blocking_for(&Subject::Pane(9001)).is_none());
    }
}
