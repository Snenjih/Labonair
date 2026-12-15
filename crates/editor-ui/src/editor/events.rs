// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! What an editor view tells its host.

use super::EditorBufferSnapshot;

/// Editor → workspace notifications.
#[derive(Clone, Debug)]
pub enum EditorEvent {
    /// Dirty flag or title-relevant state changed — re-sync the tab.
    Changed,
    /// The buffer was written to its file, whether or not it was dirty.
    Saved,
    /// Accepted diagnostics changed in the shared project registry.
    ProjectDiagnosticsChanged,
    /// The project diagnostics result view requested a refresh across open editors.
    ProjectDiagnosticsRefreshRequested,
    /// The user made their first edit — a peek tab should become permanent.
    Edited,
    /// A different group of this editor took focus (a mirror pane was
    /// clicked); the Workspace moves its active pane to the group's pane.
    GroupFocused(labonair_editor::EditorGroupId),
    /// The content or file identity of an editor buffer changed.
    BufferChanged(EditorBufferSnapshot),
    /// Vim `:q` / `:wq` — the hosting workspace should close this editor's tab.
    CloseRequested,
}
