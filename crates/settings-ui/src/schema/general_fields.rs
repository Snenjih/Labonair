// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Settings fields of the general area.

use super::*;

pub(super) fn fields() -> Vec<AnyField> {
    use FieldControl::{Segmented, Select, Switch, Tiles};
    vec![
        field!(
            general.theme,
            "theme",
            Tiles(COLOR_SCHEME_TILES),
            "Color scheme",
            "Auto follows the system appearance; Light and Dark pin it."
        ),
        field!(
            general.restore_window_state,
            "restoreWindowState",
            Switch,
            "Restore window",
            "Restore window size & position on launch."
        ),
        field!(
            general.default_startup_tab,
            "defaultStartupTab",
            Segmented(&[("terminal", "Terminal"), ("empty", "Empty")]),
            "Startup tab",
            "What opens on launch when there is no session to restore."
        ),
        field!(
            general.check_for_updates,
            "checkForUpdates",
            Switch,
            "Check for updates",
            "Check for new versions automatically."
        ),
        field!(
            general.session_restore,
            "sessionRestore",
            Switch,
            "Session restore",
            "Bring back tabs, SSH connections, SFTP paths and editor files on the next launch, and recreate terminal sessions (with scrollback) and resume agents such as claude or codex after the session server restarts."
        ),
        field!(
            general.control_socket,
            "controlSocket",
            Select(&[("off", "Off"), ("on", "On")]),
            "Local control socket",
            "Allow same-user local CLI and automation clients to control this app."
        ),
        field_with_details!(
            general.server_lifetime,
            "serverLifetime",
            Tiles(SERVER_LIFETIME_TILES),
            "Server lifetime",
            "Whether the Labonair server stops when the last app window closes. Sessions always live in the server either way.",
            "",
            "Applies the next time the app starts.",
            FieldControlLayout::Trailing
        ),
    ]
}
