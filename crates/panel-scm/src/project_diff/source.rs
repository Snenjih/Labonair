// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Pure source identity, base-picker and read-only patch helpers.

use super::*;

/// Branch names for the base picker: local branches first, then remotes,
/// each group alphabetical, `HEAD`-style aliases excluded.
pub(super) fn branch_choices(branches: &[labonair_git::Branch]) -> Vec<String> {
    let mut names: Vec<(bool, String)> = branches
        .iter()
        .filter(|b| !b.name.ends_with("/HEAD"))
        .map(|b| (b.is_remote, b.name.clone()))
        .collect();
    names.sort();
    names.dedup();
    names.into_iter().map(|(_, name)| name).collect()
}

/// What the diff header names: the kind of comparison and its anchors.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum TitleParts {
    /// A single commit or stash: kind badge, short hash chip, subject.
    Revision {
        kind: &'static str,
        short: String,
        subject: String,
    },
    /// Two branches compared through their merge base.
    Branches {
        base: String,
        head: String,
    },
    Plain(String),
}

pub(super) fn title_parts(source: &DiffSource) -> TitleParts {
    match source {
        DiffSource::Commit { hash, subject } | DiffSource::Stash { hash, subject } => {
            TitleParts::Revision {
                kind: if matches!(source, DiffSource::Commit { .. }) {
                    "Commit"
                } else {
                    "Stash"
                },
                short: hash.chars().take(7).collect(),
                subject: subject.clone(),
            }
        }
        DiffSource::Branch { base, head } => TitleParts::Branches {
            base: base.clone(),
            head: head.clone(),
        },
        DiffSource::WorkingTree => TitleParts::Plain("Uncommitted Changes".to_string()),
        DiffSource::Staged => TitleParts::Plain("Staged Changes".to_string()),
        DiffSource::Unstaged => TitleParts::Plain("Unstaged Changes".to_string()),
        DiffSource::File { path } => TitleParts::Plain(format!("Changes: {path}")),
        DiffSource::Text { title, .. } => TitleParts::Plain(title.clone()),
        DiffSource::Since { base } => TitleParts::Plain(format!("Changes since {base}")),
    }
}

impl TitleParts {
    /// The one-line form used for tooltips and accessibility.
    pub(super) fn plain(&self) -> String {
        match self {
            TitleParts::Revision {
                kind,
                short,
                subject,
            } if subject.is_empty() => format!("{kind} {short}"),
            TitleParts::Revision {
                kind,
                short,
                subject,
            } => format!("{kind} {short}  {subject}"),
            TitleParts::Branches { base, head } => format!("Branch {base} \u{2192} {head}"),
            TitleParts::Plain(text) => text.clone(),
        }
    }
}

pub(super) fn stage_failure(unstage: bool) -> &'static str {
    if unstage {
        "Unstage failed"
    } else {
        "Stage failed"
    }
}

pub(super) fn same_repository_context(
    left_root: Option<&str>,
    left_session: Option<&str>,
    right_root: &str,
    right_session: Option<&str>,
) -> bool {
    left_root == Some(right_root) && left_session == right_session
}

/// Whether two requests review the same thing (a re-request then keeps fold
/// state and cursor instead of resetting them).
pub(super) fn same_source(left: &DiffSource, right: &DiffSource) -> bool {
    match (left, right) {
        (DiffSource::WorkingTree, DiffSource::WorkingTree)
        | (DiffSource::Staged, DiffSource::Staged)
        | (DiffSource::Unstaged, DiffSource::Unstaged) => true,
        (DiffSource::File { path: l }, DiffSource::File { path: r }) => l == r,
        (DiffSource::Text { title: l, .. }, DiffSource::Text { title: r, .. }) => l == r,
        (DiffSource::Since { base: l }, DiffSource::Since { base: r }) => l == r,
        (DiffSource::Commit { hash: l, .. }, DiffSource::Commit { hash: r, .. })
        | (DiffSource::Stash { hash: l, .. }, DiffSource::Stash { hash: r, .. }) => l == r,
        (
            DiffSource::Branch {
                base: lb, head: lh, ..
            },
            DiffSource::Branch {
                base: rb, head: rh, ..
            },
        ) => lb == rb && lh == rh,
        _ => false,
    }
}

/// Splits a whole read-only patch into per-file inputs.
pub(super) fn read_only_inputs(text: &str) -> Vec<FileInput> {
    parse_diff_hunks(text)
        .into_iter()
        .map(|diff: FileDiff| FileInput {
            path: diff.path.clone(),
            untracked: false,
            conflicted: false,
            conflict_text: None,
            diffs: vec![(HunkStage::ReadOnly, diff)],
            raw: Vec::new(),
        })
        .collect()
}

/// Fetches the staged / unstaged / untracked patch of every requested file
/// concurrently and groups them per path.
pub(super) async fn load_working_tree(
    git: Arc<dyn GitService>,
    tokio: TokioHandle,
    root: String,
    session: Option<String>,
    files: Vec<ProjectDiffFile>,
) -> Result<Vec<FileInput>, String> {
    let mut jobs = Vec::new();
    for file in files {
        let (git, root, session) = (git.clone(), root.clone(), session.clone());
        jobs.push((
            file.clone(),
            tokio.spawn(async move {
                // Whole-file context feeds expandable excerpts; very large
                // files overflow the cap and fall back to the plain patch.
                let full = git
                    .diff_full(
                        root.clone(),
                        file.path.clone(),
                        file.staged,
                        Some(file.untracked),
                        session.clone(),
                    )
                    .await;
                match full {
                    Ok(text) if !text.contains("[diff truncated") => Ok(text),
                    _ => {
                        git.diff(
                            root,
                            file.path,
                            file.staged,
                            Some(false),
                            Some(file.untracked),
                            session,
                        )
                        .await
                    }
                }
            }),
        ));
    }
    let mut inputs: Vec<FileInput> = Vec::new();
    let mut first_error = None;
    for (file, job) in jobs {
        let text = match job.await.unwrap_or_else(|e| Err(e.to_string())) {
            Ok(text) => text,
            Err(e) => {
                first_error.get_or_insert(e);
                continue;
            }
        };
        let stage = if file.staged {
            HunkStage::Staged
        } else {
            HunkStage::Unstaged
        };
        let idx = match inputs.iter().position(|i| i.path == file.path) {
            Some(idx) => idx,
            None => {
                inputs.push(FileInput {
                    path: file.path.clone(),
                    untracked: file.untracked,
                    conflicted: file.conflicted,
                    // Local conflicted files list their blocks for resolution.
                    conflict_text: if file.conflicted && session.is_none() {
                        tokio::fs::read_to_string(std::path::Path::new(&root).join(&file.path))
                            .await
                            .ok()
                    } else {
                        None
                    },
                    diffs: Vec::new(),
                    raw: Vec::new(),
                });
                inputs.len() - 1
            }
        };
        match parse_diff_hunks(&text).into_iter().next() {
            Some(diff) if !diff.hunks.is_empty() => {
                inputs[idx].diffs.push((stage, regroup_full_context(diff)))
            }
            _ => inputs[idx]
                .raw
                .extend(text.lines().take(20_000).map(str::to_string)),
        }
    }
    match (inputs.is_empty(), first_error) {
        (true, Some(e)) => Err(e),
        _ => Ok(inputs),
    }
}
