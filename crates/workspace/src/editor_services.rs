// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The `EditorServices` controller: the Editor-capability handles Workspace
//! injects into every `EditorView`, plus the per-Space diagnostics projection.

use std::collections::HashMap;
use std::sync::Arc;

use labonair_editor::{LanguageServers, LanguageServiceRuntime, ProjectDiagnosticRegistry};

use crate::editor_git_bridge::WorkspaceGitBridge;
use crate::spaces::SpaceId;

pub(crate) struct EditorServices {
    /// Workspace-owned adapter for editor Git projections and typed hunk
    /// actions. Git remains the sole repository/index owner.
    pub(crate) git_bridge: Arc<WorkspaceGitBridge>,
    /// Shared Editor-owned language-service composition runtime. Workspace
    /// stores only the injected handle; process/document state stays in the
    /// editor capability.
    pub(crate) language_services: Arc<LanguageServiceRuntime>,
    pub(crate) language_servers: LanguageServers,
    /// Shared typed projection of diagnostics from the open Editor buffers.
    pub(crate) diagnostics: HashMap<SpaceId, ProjectDiagnosticRegistry>,
}
