// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Typed notifications for background-host / session status, so
//! `host_sessions.rs` carries no inline titles, dedupe keys or toast timings.

use gpui::SharedString;
use labonair_notifications::Notification;
use std::time::Duration;

use crate::host_sessions::{HOST_RESTART_ACTION, ORPHANS_MANAGE_ACTION, ORPHANS_OPEN_ACTION};

const SOURCE: &str = "terminal";
const TOAST: Duration = Duration::from_secs(8);

pub(crate) fn terminal_gone() -> Notification {
    Notification::info("Terminal is gone", "It ended in the background host.")
        .source(SOURCE)
        .dedupe_key("terminal:background-terminal-gone")
        .toast_for(TOAST)
}

pub(crate) fn no_background_sessions() -> Notification {
    Notification::info("No background sessions", "Nothing to recover.")
        .source(SOURCE)
        .dedupe_key("terminal:no-background-sessions")
}

pub(crate) fn orphans_found(title: impl Into<SharedString>) -> Notification {
    Notification::info(
        title,
        "Terminals are still running in the background host and no tab shows them.",
    )
    .source(SOURCE)
    .dedupe_key("terminal:orphan-sessions")
    .action(ORPHANS_OPEN_ACTION, "Open")
    .action(ORPHANS_MANAGE_ACTION, "Manage")
    .toast_for(Duration::from_secs(15))
}

pub(crate) fn open_session_failed(err: impl Into<SharedString>) -> Notification {
    Notification::error(
        "Could not open background session",
        "The session could not be attached.",
    )
    .source(SOURCE)
    .details(err)
    .toast_for(TOAST)
}

/// Deliberately has no source, as before.
pub(crate) fn host_off() -> Notification {
    Notification::info(
        "Background host is off",
        "Enable the detached session host in Settings first.",
    )
}

pub(crate) fn restart_confirm(body: impl Into<SharedString>) -> Notification {
    Notification::warning("Restart background host?", body)
        .source(SOURCE)
        .dedupe_key("terminal:host-restart-confirm")
        .action(HOST_RESTART_ACTION, "Restart host")
}

pub(crate) fn host_restarted() -> Notification {
    Notification::success("Background host restarted", "Started a fresh host.")
        .source(SOURCE)
        .toast_for(TOAST)
}

pub(crate) fn host_restart_failed(error: impl Into<SharedString>) -> Notification {
    Notification::error(
        "Background host restart failed",
        "Could not start a fresh host.",
    )
    .details(error)
    .source(SOURCE)
    .toast_for(TOAST)
}

pub(crate) fn not_hosted() -> Notification {
    Notification::info(
        "Not a background-host terminal",
        "This command applies to terminals running in the background session host.",
    )
    .source(SOURCE)
    .dedupe_key("terminal:not-hosted")
}

pub(crate) fn host_status(sessions: usize, exited: usize) -> Notification {
    Notification::info(
        "Background host",
        format!("{sessions} sessions, {exited} exited."),
    )
    .source(SOURCE)
    .toast_for(TOAST)
}

pub(crate) fn host_status_failed(error: impl Into<SharedString>) -> Notification {
    Notification::error("Background host", "Could not read the host state.")
        .details(error)
        .source(SOURCE)
        .toast_for(TOAST)
}

pub(crate) fn exited_removed() -> Notification {
    Notification::success(
        "Exited sessions removed",
        "The background host forgot its exited sessions.",
    )
    .source(SOURCE)
    .toast_for(TOAST)
}

pub(crate) fn exited_remove_failed(error: impl Into<SharedString>) -> Notification {
    Notification::error(
        "Could not remove exited sessions",
        "The background host did not respond.",
    )
    .details(error)
    .source(SOURCE)
    .toast_for(TOAST)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_and_dedupe_keys() {
        let rows: Vec<(Notification, &str, Option<&str>)> = vec![
            (
                terminal_gone(),
                "Terminal is gone",
                Some("terminal:background-terminal-gone"),
            ),
            (
                no_background_sessions(),
                "No background sessions",
                Some("terminal:no-background-sessions"),
            ),
            (orphans_found("x"), "x", Some("terminal:orphan-sessions")),
            (
                open_session_failed("e"),
                "Could not open background session",
                None,
            ),
            (host_off(), "Background host is off", None),
            (
                restart_confirm("b"),
                "Restart background host?",
                Some("terminal:host-restart-confirm"),
            ),
            (host_restarted(), "Background host restarted", None),
            (
                host_restart_failed("e"),
                "Background host restart failed",
                None,
            ),
            (
                not_hosted(),
                "Not a background-host terminal",
                Some("terminal:not-hosted"),
            ),
            (host_status(2, 1), "Background host", None),
            (host_status_failed("e"), "Background host", None),
            (exited_removed(), "Exited sessions removed", None),
            (
                exited_remove_failed("e"),
                "Could not remove exited sessions",
                None,
            ),
        ];
        for (n, title, key) in rows {
            assert_eq!(n.title.as_ref(), title);
            assert_eq!(n.dedupe_key.as_ref().map(|k| k.as_ref()), key, "{title}");
        }
    }
}
