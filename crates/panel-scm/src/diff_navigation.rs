// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Selection in the change list and the hand-off to the workspace Project Diff item.

use crate::change_list::{all_change_files, bucketize, Section, Sections};
use crate::{GitPanelView, Selected};
use gpui::Context;
use labonair_commands::CommandId;
use labonair_panel::{DiffSource, ProjectDiffFile};

impl GitPanelView {
    /// The ordered change list for the current status, as Project-Diff files.
    fn change_files(&self) -> Vec<ProjectDiffFile> {
        let Some(state) = &self.state else {
            return Vec::new();
        };
        let b = bucketize(&state.status);
        let sections: Sections<'_> = [
            (Section::Conflicts, "Conflicts", &b.conflicted),
            (Section::Staged, "Staged", &b.staged),
            (Section::Unstaged, "Changes", &b.unstaged),
            (Section::Untracked, "Untracked", &b.untracked),
        ];
        all_change_files(&sections)
    }

    pub(crate) fn emit_project_diff(&mut self, selected: Option<String>, cx: &mut Context<Self>) {
        self.emit_project_diff_source(DiffSource::WorkingTree, selected, cx);
    }

    pub(crate) fn emit_project_diff_source(
        &mut self,
        source: DiffSource,
        selected: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(repo) = self.repo_root.clone() else {
            return;
        };
        let mut files = self.change_files();
        match source {
            DiffSource::Staged => files.retain(|f| f.staged),
            DiffSource::Unstaged => files.retain(|f| !f.staged),
            _ => {}
        }
        if files.is_empty() {
            return;
        }
        let id = match source {
            DiffSource::WorkingTree => CommandId::new("git::ViewUncommittedChanges"),
            DiffSource::Staged => CommandId::new("git::ViewStagedChanges"),
            DiffSource::Unstaged => CommandId::new("git::ViewUnstagedChanges"),
            _ => return,
        };
        let mut args = serde_json::json!({"repo": repo});
        if let Some(host) = &self.host_id {
            args["host"] = serde_json::json!(host);
        }
        if let Some(selected) = selected {
            args["path"] = serde_json::json!(selected);
        }
        labonair_commands::dispatch_user(cx, id, args);
    }

    /// Highlight `path`'s entry without opening a diff (the DiffView cursor
    /// moved there). The first matching change wins.
    pub fn reveal_path(&mut self, path: &str, cx: &mut Context<Self>) {
        let Some(file) = self.change_files().into_iter().find(|f| f.path == path) else {
            return;
        };
        let selected = Selected {
            path: file.path,
            staged: file.staged,
            untracked: file.untracked,
        };
        if self.selected.as_ref() != Some(&selected) {
            self.selected = Some(selected);
            cx.notify();
        }
    }

    pub(crate) fn select_file(&mut self, sel: Selected, cx: &mut Context<Self>) {
        if self.selected.as_ref() == Some(&sel) {
            self.selected = None;
        } else {
            self.selected = Some(sel.clone());
            self.emit_project_diff(Some(sel.path), cx);
        }
        cx.notify();
    }
}
