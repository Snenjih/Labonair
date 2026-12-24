// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Mapping from Git state to a [`ProjectDiffRequest`].

use std::path::Path;
use std::sync::Arc;

use labonair_git::{Branch, GitService, GitStatus};
use labonair_panel::{DiffSource, ProjectDiffFile, ProjectDiffMode, ProjectDiffRequest};

use crate::change_list::bucketize;

/// Why a [`ProjectDiffRequest`] could not be built.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiffRequestError {
    NotARepo,
    Git(String),
}

/// Every changed file, ordered Conflicts, Staged, Unstaged, Untracked. A
/// conflicted file appears once, as unstaged and conflicted.
pub fn diff_files(status: &GitStatus) -> Vec<ProjectDiffFile> {
    let buckets = bucketize(status);
    let file = |path: &str, staged, untracked, conflicted| ProjectDiffFile {
        path: path.to_string(),
        staged,
        untracked,
        conflicted,
    };
    let mut files = Vec::new();
    files.extend(
        buckets
            .conflicted
            .iter()
            .map(|f| file(&f.path, false, false, true)),
    );
    files.extend(
        buckets
            .staged
            .iter()
            .map(|f| file(&f.path, true, false, false)),
    );
    files.extend(
        buckets
            .unstaged
            .iter()
            .map(|f| file(&f.path, false, false, false)),
    );
    files.extend(
        buckets
            .untracked
            .iter()
            .map(|f| file(&f.path, false, true, false)),
    );
    files
}

/// `path` relative to `root`; a path outside `root` (or already relative) is returned unchanged.
pub fn relative_path(root: &str, path: &str) -> String {
    Path::new(path)
        .strip_prefix(root)
        .map(|relative| relative.to_string_lossy().into_owned())
        .unwrap_or_else(|_| path.to_string())
}

/// The branch "Changes since…" compares against by default.
pub fn default_base_branch(branches: &[Branch]) -> Option<String> {
    let local = |name: &str| {
        branches
            .iter()
            .any(|b| !b.is_remote && !b.is_current && b.name == name)
    };
    ["main", "master"]
        .into_iter()
        .find(|name| local(name))
        .map(str::to_string)
        .or_else(|| {
            branches
                .iter()
                .find(|b| !b.is_remote && !b.is_current)
                .map(|b| b.name.clone())
        })
}

/// Build a working-tree style request for `source`. A `target` (path under or
/// relative to the repo) is guaranteed to be in the file list and becomes the
/// initial selection.
pub async fn working_tree_diff_request(
    git: Arc<dyn GitService>,
    root: String,
    session: Option<String>,
    source: DiffSource,
    target: Option<String>,
) -> Result<ProjectDiffRequest, DiffRequestError> {
    if !git
        .is_repo(root.clone(), session.clone())
        .await
        .map_err(DiffRequestError::Git)?
    {
        return Err(DiffRequestError::NotARepo);
    }
    let repo_root = git
        .repo_root(root, session.clone())
        .await
        .map_err(DiffRequestError::Git)?;
    let state = git
        .workspace_state(repo_root.clone(), session.clone())
        .await
        .map_err(DiffRequestError::Git)?;
    let mut files = diff_files(&state.status);
    match source {
        DiffSource::Staged => files.retain(|file| file.staged),
        DiffSource::Unstaged => files.retain(|file| !file.staged),
        _ => {}
    }
    let selected = target.map(|target| {
        let selected = relative_path(&repo_root, &target);
        if !files.iter().any(|file| file.path == selected) {
            files.push(ProjectDiffFile {
                path: selected.clone(),
                staged: false,
                untracked: false,
                conflicted: false,
            });
        }
        selected
    });
    Ok(ProjectDiffRequest {
        repo_root,
        session_id: session,
        source,
        files,
        selected,
        mode: ProjectDiffMode::Unified,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use labonair_git::FileStatus;

    fn file(path: &str, conflicted: bool) -> FileStatus {
        FileStatus {
            path: path.into(),
            original_path: None,
            index_status: 'M',
            worktree_status: '.',
            submodule: None,
            conflicted,
        }
    }

    fn branch(name: &str, is_current: bool, is_remote: bool) -> Branch {
        Branch {
            name: name.into(),
            is_current,
            is_remote,
            upstream: None,
            ahead: 0,
            behind: 0,
            author: None,
            committed_relative: None,
            subject: None,
        }
    }

    #[test]
    fn diff_files_orders_sections_and_files_a_conflict_once() {
        let status = GitStatus {
            staged: vec![file("conflict", true), file("staged", false)],
            unstaged: vec![file("conflict", true), file("unstaged", false)],
            untracked: vec![file("new", false)],
            has_conflicts: true,
            merge_in_progress: true,
            rebase_in_progress: false,
            cherry_pick_in_progress: false,
            ahead: 0,
            behind: 0,
        };
        let got: Vec<_> = diff_files(&status)
            .into_iter()
            .map(|f| (f.path, f.staged, f.untracked, f.conflicted))
            .collect();
        assert_eq!(
            got,
            vec![
                ("conflict".into(), false, false, true),
                ("staged".into(), true, false, false),
                ("unstaged".into(), false, false, false),
                ("new".into(), false, true, false),
            ]
        );
    }

    #[test]
    fn relative_paths_are_repo_scoped() {
        assert_eq!(relative_path("/repo", "/repo/src/lib.rs"), "src/lib.rs");
        assert_eq!(relative_path("/repo", "src/lib.rs"), "src/lib.rs");
    }

    #[test]
    fn default_base_prefers_main_then_master_then_any_local() {
        let b = |list: &[(&str, bool, bool)]| {
            default_base_branch(
                &list
                    .iter()
                    .map(|(n, c, r)| branch(n, *c, *r))
                    .collect::<Vec<_>>(),
            )
        };
        assert_eq!(
            b(&[("dev", false, false), ("main", false, false)]),
            Some("main".into())
        );
        assert_eq!(
            b(&[("dev", false, false), ("master", false, false)]),
            Some("master".into())
        );
        assert_eq!(
            b(&[("main", true, false), ("dev", false, false)]),
            Some("dev".into())
        );
        assert_eq!(b(&[("main", false, true)]), None);
    }
}
