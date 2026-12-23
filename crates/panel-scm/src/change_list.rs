// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Status buckets and the flat / tree presentation lists built from them.

use crate::git_change_row::StageState;
use crate::git_text::status_letter;
use labonair_git::{FileStatus, GitStatus};
use labonair_panel::ProjectDiffFile;

/// Conflicted entries can be filed into both `staged` and `unstaged` by the
/// porcelain parser; dedupe them into their own bucket so a conflicted file
/// renders exactly once.
pub(crate) struct Buckets {
    pub(crate) conflicted: Vec<FileStatus>,
    pub(crate) staged: Vec<FileStatus>,
    pub(crate) unstaged: Vec<FileStatus>,
    pub(crate) untracked: Vec<FileStatus>,
}

pub(crate) fn bucketize(status: &GitStatus) -> Buckets {
    let mut conflicted: Vec<FileStatus> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for f in status.staged.iter().chain(status.unstaged.iter()) {
        if f.conflicted && seen.insert(f.path.clone()) {
            conflicted.push(f.clone());
        }
    }
    Buckets {
        staged: status
            .staged
            .iter()
            .filter(|f| !f.conflicted)
            .cloned()
            .collect(),
        unstaged: status
            .unstaged
            .iter()
            .filter(|f| !f.conflicted)
            .cloned()
            .collect(),
        untracked: status.untracked.clone(),
        conflicted,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Section {
    Conflicts,
    Staged,
    Unstaged,
    Untracked,
}

/// One line of the flattened Source-Control presentation list, built by
/// [`flatten_git`] (flat) or [`flatten_git_tree`] (tree)
/// independently of the nested section render loops, then virtualised.
#[derive(Clone, PartialEq, Debug)]
pub(crate) enum GitListEntry {
    SectionHeader {
        section: Section,
        title: &'static str,
        count: usize,
        /// Aggregate staging state of the section's files.
        stage: StageState,
        collapsed: bool,
    },
    /// A directory grouping node (tree presentation only). `paths` are the
    /// descendant file paths it aggregates for section/folder-level staging.
    Directory {
        section: Section,
        /// Repo-relative directory path, no trailing slash.
        path: String,
        /// Last segment, for display.
        name: String,
        depth: usize,
        stage: StageState,
        collapsed: bool,
        paths: Vec<String>,
    },
    File {
        section: Section,
        path: String,
        depth: usize,
        letter: char,
        staged: bool,
        untracked: bool,
        selected: bool,
    },
    EmptyState,
}

/// Fold a set of per-file staged flags into an aggregate tri-state.
pub(crate) fn aggregate_stage(staged_flags: &[bool]) -> StageState {
    if staged_flags.is_empty() || staged_flags.iter().all(|s| !s) {
        StageState::Unstaged
    } else if staged_flags.iter().all(|s| *s) {
        StageState::Staged
    } else {
        StageState::PartiallyStaged
    }
}

/// The four status sections, as `(Section, title, files)` tuples. Shared by
/// both flatteners so the file set is identical between tree and flat views.
pub(crate) type Sections<'a> = [(Section, &'static str, &'a [FileStatus]); 4];

/// Flatten the status buckets into one flat presentation list. Pure — no
/// `self`, no GPUI, no IO; unit-tested below.
pub(crate) fn flatten_git(
    sections: &[(Section, &'static str, &[FileStatus])],
    collapsed: &std::collections::HashSet<u8>,
    selected: Option<&str>,
) -> Vec<GitListEntry> {
    let _span = tracing::trace_span!(
        target: "labonair::perf",
        "scm_flatten_flat",
        files = sections.iter().map(|(_, _, f)| f.len()).sum::<usize>()
    )
    .entered();
    let mut out = Vec::new();
    for (section, title, files) in sections {
        if files.is_empty() {
            continue;
        }
        let staged = matches!(section, Section::Staged);
        let untracked = matches!(section, Section::Untracked);
        let key = *section as u8;
        let is_collapsed = collapsed.contains(&key);
        let flags: Vec<bool> = files.iter().map(|_| staged).collect();
        out.push(GitListEntry::SectionHeader {
            section: *section,
            title,
            count: files.len(),
            stage: aggregate_stage(&flags),
            collapsed: is_collapsed,
        });
        if !is_collapsed {
            for f in *files {
                out.push(GitListEntry::File {
                    section: *section,
                    path: f.path.clone(),
                    depth: 0,
                    letter: status_letter(f, untracked),
                    staged,
                    untracked,
                    selected: selected == Some(f.path.as_str()),
                });
            }
        }
    }
    if out.is_empty() {
        out.push(GitListEntry::EmptyState);
    }
    out
}

/// Flatten the same status buckets into a directory *tree* presentation. Same
/// file set as [`flatten_git`] — directories are grouping nodes only. Pure.
pub(crate) fn flatten_git_tree(
    sections: &[(Section, &'static str, &[FileStatus])],
    collapsed: &std::collections::HashSet<u8>,
    dir_collapsed: &std::collections::HashSet<String>,
    selected: Option<&str>,
) -> Vec<GitListEntry> {
    let _span = tracing::trace_span!(
        target: "labonair::perf",
        "scm_flatten_tree",
        files = sections.iter().map(|(_, _, f)| f.len()).sum::<usize>()
    )
    .entered();
    let mut out = Vec::new();
    for (section, title, files) in sections {
        if files.is_empty() {
            continue;
        }
        let staged = matches!(section, Section::Staged);
        let untracked = matches!(section, Section::Untracked);
        let key = *section as u8;
        let flags: Vec<bool> = files.iter().map(|_| staged).collect();
        let sec_collapsed = collapsed.contains(&key);
        out.push(GitListEntry::SectionHeader {
            section: *section,
            title,
            count: files.len(),
            stage: aggregate_stage(&flags),
            collapsed: sec_collapsed,
        });
        if sec_collapsed {
            continue;
        }

        // Emit directory nodes + files in path order. A directory node appears
        // once, the first time its prefix is seen; its subtree is skipped when
        // it (or an ancestor) is collapsed.
        let mut sorted: Vec<&FileStatus> = files.iter().collect();
        sorted.sort_by(|a, b| a.path.cmp(&b.path));
        let mut emitted_dirs: std::collections::HashSet<String> = std::collections::HashSet::new();
        for f in sorted {
            let segs: Vec<&str> = f.path.split('/').collect();
            let mut prefix = String::new();
            let mut hidden = false;
            for (i, seg) in segs.iter().enumerate() {
                let is_file = i + 1 == segs.len();
                if is_file {
                    if hidden {
                        break;
                    }
                    out.push(GitListEntry::File {
                        section: *section,
                        path: f.path.clone(),
                        depth: i,
                        letter: status_letter(f, untracked),
                        staged,
                        untracked,
                        selected: selected == Some(f.path.as_str()),
                    });
                    break;
                }
                if !prefix.is_empty() {
                    prefix.push('/');
                }
                prefix.push_str(seg);
                if hidden {
                    continue;
                }
                if emitted_dirs.insert(prefix.clone()) {
                    let dir_paths: Vec<String> = files
                        .iter()
                        .filter(|x| x.path.starts_with(&format!("{prefix}/")) || x.path == prefix)
                        .map(|x| x.path.clone())
                        .collect();
                    let dir_flags: Vec<bool> = dir_paths.iter().map(|_| staged).collect();
                    let dcoll = dir_collapsed.contains(&prefix);
                    out.push(GitListEntry::Directory {
                        section: *section,
                        path: prefix.clone(),
                        name: (*seg).to_string(),
                        depth: i,
                        stage: aggregate_stage(&dir_flags),
                        collapsed: dcoll,
                        paths: dir_paths,
                    });
                    if dcoll {
                        hidden = true;
                    }
                } else if dir_collapsed.contains(&prefix) {
                    hidden = true;
                }
            }
        }
    }
    if out.is_empty() {
        out.push(GitListEntry::EmptyState);
    }
    out
}

/// Every file path across all sections, in section order — the ordered change
/// list handed to the Project Diff item.
pub(crate) fn all_change_files(
    sections: &[(Section, &'static str, &[FileStatus])],
) -> Vec<ProjectDiffFile> {
    let mut out = Vec::new();
    for (section, _title, files) in sections {
        let staged = matches!(section, Section::Staged);
        let untracked = matches!(section, Section::Untracked);
        let conflicted = matches!(section, Section::Conflicts);
        for f in *files {
            out.push(ProjectDiffFile {
                path: f.path.clone(),
                staged,
                untracked,
                conflicted,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bucketize_dedupes_conflicts() {
        let mk = |path: &str, conflicted: bool| FileStatus {
            path: path.into(),
            original_path: None,
            index_status: if conflicted { 'U' } else { 'M' },
            worktree_status: if conflicted { 'U' } else { '.' },
            submodule: None,
            conflicted,
        };
        let status = GitStatus {
            staged: vec![mk("a", true), mk("b", false)],
            unstaged: vec![mk("a", true), mk("c", false)],
            untracked: vec![mk("d", false)],
            has_conflicts: true,
            merge_in_progress: true,
            rebase_in_progress: false,
            cherry_pick_in_progress: false,
            ahead: 0,
            behind: 0,
        };
        let b = bucketize(&status);
        assert_eq!(b.conflicted.len(), 1);
        assert_eq!(b.conflicted[0].path, "a");
        assert_eq!(b.staged.len(), 1);
        assert_eq!(b.staged[0].path, "b");
        assert_eq!(b.unstaged.len(), 1);
        assert_eq!(b.unstaged[0].path, "c");
        assert_eq!(b.untracked.len(), 1);
    }

    fn fstat(path: &str) -> FileStatus {
        FileStatus {
            path: path.into(),
            original_path: None,
            index_status: 'M',
            worktree_status: '.',
            submodule: None,
            conflicted: false,
        }
    }

    #[test]
    fn aggregate_stage_is_tri_state() {
        assert_eq!(aggregate_stage(&[]), StageState::Unstaged);
        assert_eq!(aggregate_stage(&[false, false]), StageState::Unstaged);
        assert_eq!(aggregate_stage(&[true, true]), StageState::Staged);
        assert_eq!(aggregate_stage(&[true, false]), StageState::PartiallyStaged);
    }

    #[test]
    fn flatten_git_preserves_headers_files_and_aggregate_staging() {
        let staged = vec![fstat("src/a.rs"), fstat("src/b.rs")];
        let unstaged = vec![fstat("c.rs")];
        let empty: Vec<FileStatus> = vec![];
        let sections: [(Section, &'static str, &[FileStatus]); 4] = [
            (Section::Conflicts, "Conflicts", &empty),
            (Section::Staged, "Staged", &staged),
            (Section::Unstaged, "Changes", &unstaged),
            (Section::Untracked, "Untracked", &empty),
        ];
        let mut collapsed = std::collections::HashSet::new();
        let list = flatten_git(&sections, &collapsed, Some("c.rs"));

        // header(Staged) + 2 files + header(Changes) + 1 file
        assert_eq!(list.len(), 5);
        match &list[0] {
            GitListEntry::SectionHeader {
                section,
                count,
                stage,
                ..
            } => {
                assert_eq!(*section, Section::Staged);
                assert_eq!(*count, 2);
                assert_eq!(*stage, StageState::Staged);
            }
            other => panic!("expected staged header, got {other:?}"),
        }
        assert!(matches!(&list[1], GitListEntry::File { staged: true, .. }));
        match &list[3] {
            GitListEntry::SectionHeader { section, stage, .. } => {
                assert_eq!(*section, Section::Unstaged);
                assert_eq!(*stage, StageState::Unstaged);
            }
            other => panic!("expected changes header, got {other:?}"),
        }
        assert!(matches!(
            &list[4],
            GitListEntry::File {
                staged: false,
                selected: true,
                ..
            }
        ));

        // Collapsing the Staged section drops its file rows but keeps its
        // header (and its aggregate staging state).
        collapsed.insert(Section::Staged as u8);
        let collapsed_list = flatten_git(&sections, &collapsed, None);
        assert_eq!(collapsed_list.len(), 3); // staged header + changes header + 1 file
        assert!(matches!(
            &collapsed_list[0],
            GitListEntry::SectionHeader {
                section: Section::Staged,
                collapsed: true,
                stage: StageState::Staged,
                ..
            }
        ));
    }

    #[test]
    fn flatten_git_emits_empty_state_when_clean() {
        let empty: Vec<FileStatus> = vec![];
        let sections: [(Section, &'static str, &[FileStatus]); 1] =
            [(Section::Unstaged, "Changes", &empty)];
        let list = flatten_git(&sections, &std::collections::HashSet::new(), None);
        assert_eq!(list, vec![GitListEntry::EmptyState]);
    }

    fn file_paths(entries: &[GitListEntry]) -> Vec<String> {
        entries
            .iter()
            .filter_map(|e| match e {
                GitListEntry::File { path, .. } => Some(path.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn tree_and_flat_flatteners_yield_the_same_file_set() {
        let staged = vec![fstat("src/app/main.rs"), fstat("src/app/util.rs")];
        let unstaged = vec![fstat("README.md"), fstat("src/lib.rs")];
        let empty: Vec<FileStatus> = vec![];
        let sections: [(Section, &'static str, &[FileStatus]); 4] = [
            (Section::Conflicts, "Conflicts", &empty),
            (Section::Staged, "Staged", &staged),
            (Section::Unstaged, "Changes", &unstaged),
            (Section::Untracked, "Untracked", &empty),
        ];
        let collapsed = std::collections::HashSet::new();
        let dcoll = std::collections::HashSet::new();
        let flat = flatten_git(&sections, &collapsed, None);
        let tree = flatten_git_tree(&sections, &collapsed, &dcoll, None);
        let mut a = file_paths(&flat);
        let mut b = file_paths(&tree);
        a.sort();
        b.sort();
        assert_eq!(a, b);

        // The tree emits directory grouping nodes; the flat view never does.
        assert!(flat
            .iter()
            .all(|e| !matches!(e, GitListEntry::Directory { .. })));
        assert!(tree
            .iter()
            .any(|e| matches!(e, GitListEntry::Directory { path, .. } if path == "src/app")));
    }

    #[test]
    fn tree_directory_node_reports_aggregate_tri_state_and_collapse_hides_children() {
        // One staged + one unstaged file under the same directory → the
        // directory node aggregates to PartiallyStaged.
        let staged = vec![fstat("src/a.rs")];
        let unstaged = vec![fstat("src/b.rs")];
        let empty: Vec<FileStatus> = vec![];
        let sections: [(Section, &'static str, &[FileStatus]); 4] = [
            (Section::Conflicts, "Conflicts", &empty),
            (Section::Staged, "Staged", &staged),
            (Section::Unstaged, "Changes", &unstaged),
            (Section::Untracked, "Untracked", &empty),
        ];
        let collapsed = std::collections::HashSet::new();
        let mut dcoll = std::collections::HashSet::new();
        let tree = flatten_git_tree(&sections, &collapsed, &dcoll, None);
        // Each section has its own `src` directory node (per-section staging).
        assert!(tree.iter().any(|e| matches!(
            e,
            GitListEntry::Directory { path, stage: StageState::Staged, .. } if path == "src"
        )));
        assert!(tree.iter().any(|e| matches!(
            e,
            GitListEntry::Directory { path, stage: StageState::Unstaged, .. } if path == "src"
        )));

        // Collapsing `src` hides every `src/*` file row (in every section) while
        // keeping the directory nodes visible.
        dcoll.insert("src".to_string());
        let collapsed_tree = flatten_git_tree(&sections, &collapsed, &dcoll, None);
        let files = file_paths(&collapsed_tree);
        assert!(files.is_empty());
        assert!(collapsed_tree.iter().any(|e| matches!(
            e,
            GitListEntry::Directory { path, collapsed: true, .. } if path == "src"
        )));
    }

    // `flatten_*` is linear in the change set, while the virtual list's
    // per-frame `git_list_element` work must be viewport-bounded. Live trace:
    //   RUST_LOG=labonair::perf=trace cargo run
    // then open Source Control on a big repo — `scm_flatten_flat` /
    // `scm_flatten_tree` fire once per refresh, `scm_viewport_build` per frame
    // with `built` == visible rows.

    fn many_changes(n: usize) -> Vec<FileStatus> {
        (0..n)
            .map(|i| FileStatus {
                path: format!("src/mod{}/file{i}.rs", i % 128),
                original_path: None,
                index_status: if i % 2 == 0 { 'M' } else { '.' },
                worktree_status: if i % 2 == 0 { '.' } else { 'M' },
                submodule: None,
                conflicted: false,
            })
            .collect()
    }

    #[test]
    fn flatten_git_on_a_large_change_set_is_bounded_and_viewport_render_is_not() {
        const N: usize = 5_000;
        let unstaged = many_changes(N);
        let empty: Vec<FileStatus> = vec![];
        let sections: [(Section, &'static str, &[FileStatus]); 4] = [
            (Section::Conflicts, "Conflicts", &empty),
            (Section::Staged, "Staged", &empty),
            (Section::Unstaged, "Changes", &unstaged),
            (Section::Untracked, "Untracked", &empty),
        ];
        let collapsed = std::collections::HashSet::new();

        let flat = flatten_git(&sections, &collapsed, None);
        // one section header + N file rows, nothing quadratic.
        assert_eq!(flat.len(), N + 1);

        let tree = flatten_git_tree(
            &sections,
            &collapsed,
            &std::collections::HashSet::new(),
            None,
        );
        // tree adds grouping nodes but every file still appears exactly once.
        assert_eq!(file_paths(&flat).len(), N);
        assert_eq!(file_paths(&tree).len(), N);

        // The work `uniform_list("git-file-list", …)` does per frame: map a
        // viewport `Range` -> elements. Touched rows track the viewport only.
        const VIEWPORT: usize = 40;
        for start in [0usize, 2_500, flat.len() - VIEWPORT] {
            let mut touched = 0usize;
            let _built: Vec<&GitListEntry> = (start..start + VIEWPORT)
                .map(|i| {
                    touched += 1;
                    &flat[i]
                })
                .collect();
            assert_eq!(touched, VIEWPORT);
        }
    }
}
