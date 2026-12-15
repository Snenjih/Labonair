// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

use crate::QuitKind;

/// Events emitted by the workspace for actions owned by another surface.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorkspaceEvent {
    /// Ask the application shell to present the native project-folder picker,
    /// re-rooting the *current* space.
    OpenProject,
    /// Ask the application shell to present the native project-folder picker
    /// for a new space while leaving the current space's identity untouched.
    NewProjectSpace,
    /// Ask the application shell to show or hide the workspace search overlay.
    ToggleSearch,
    /// Ask the application shell to show or hide the file finder.
    ToggleFileFinder,
    /// Ask the application shell to open Settings on the Hosts page.
    OpenHosts,
    /// Ask the application shell to open Settings on the Sessions & Host page.
    OpenSessionsSettings,
    /// Ask the application shell to present the port-forward editor modal.
    OpenForwardEditor {
        host_id: Option<String>,
        quick: Option<labonair_forwards::QuickSpec>,
        /// A saved forward to edit; saving upserts by its id.
        edit: Option<labonair_forwards::SavedForward>,
    },
    /// The DiffView cursor moved into this repo-relative file; the Source
    /// Control panel selects the matching entry.
    DiffCursorFile(String),
    /// Ask the shell to open the forwards popover or the editor when empty.
    ManageForwards,
    /// Ask the shell to present the prompt dialog of an `AwaitingInput` forward.
    OpenForwardPrompt(labonair_ssh::ForwardId),
    /// Ask the shell to open `See / Manage Terminals`.
    ManageTerminals,
    /// The quit confirmation was accepted: the shell finishes what was asked
    /// for (saves the window geometry, flushes settings).
    QuitConfirmed(QuitKind),
}
