// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! `ProjectDiffState` — the workspace Diff item and the diff-command context
//! around it (ADR 0023).

use gpui::Entity;
use labonair_panel_scm::project_diff::ProjectDiffView;

use crate::git_diff_commands::GitCommandTarget;

/// The single lazily created Diff view, the repository and host it currently
/// shows, and the file marked by "Select for Compare". Behavior stays in
/// `git_diff_commands`.
#[derive(Default)]
pub(crate) struct ProjectDiffState {
    pub(crate) view: Option<Entity<ProjectDiffView>>,
    pub(crate) host_id: Option<String>,
    pub(crate) target: Option<GitCommandTarget>,
    /// Absolute path of the file marked by "Select for Compare".
    pub(crate) compare_mark: Option<String>,
}
