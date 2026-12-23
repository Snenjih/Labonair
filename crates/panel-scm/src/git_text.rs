// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Pure text interpretation of git errors, refs, remote URLs and user input.

use labonair_git::{Branch, FileStatus};

/// Case-insensitive substring filter over branches of one kind (local or
/// remote). An empty/whitespace filter returns every branch of that kind.
pub fn filter_branches<'a>(branches: &'a [Branch], filter: &str, remote: bool) -> Vec<&'a Branch> {
    let f = filter.trim().to_lowercase();
    branches
        .iter()
        .filter(|b| b.is_remote == remote)
        .filter(|b| f.is_empty() || b.name.to_lowercase().contains(&f))
        .collect()
}

/// Maps a raw `git checkout` failure to a user-facing message.
pub fn map_checkout_error(err: &str) -> String {
    if err.contains("overwritten") {
        "Could not checkout: uncommitted changes would be overwritten. Stash your changes first."
            .to_string()
    } else {
        format!("Could not checkout: {err}")
    }
}

/// A `git branch -d` refusal because the branch still has unmerged commits,
/// which escalates to the "force delete?" confirm. Older git versions word it
/// as "is not an ancestor".
pub fn is_unmerged_branch_error(err: &str) -> bool {
    err.contains("not fully merged") || err.contains("is not an ancestor")
}

/// Display label for a stash entry (`"WIP"` for a blank
/// message).
pub fn stash_display_message(msg: &str) -> String {
    let t = msg.trim();
    if t.is_empty() {
        "WIP".to_string()
    } else {
        t.to_string()
    }
}

/// `git stash pop`/`apply` that hit merge conflicts — the entry is kept (pop
/// behaves like apply) and the working tree carries the conflicts.
pub fn is_stash_conflict_error(err: &str) -> bool {
    err.contains("conflict") || err.contains("CONFLICT")
}

/// Message shown for a conflicting stash pop/apply.
pub fn stash_conflict_message(err: &str) -> String {
    if is_stash_conflict_error(err) {
        "Conflicts after stash apply \u{2014} the stash was kept; resolve the conflicts in the working tree".to_string()
    } else {
        err.to_string()
    }
}

/// Detached-HEAD label produced by the backend; branch creation unwraps it
/// to the bare short hash so `git branch <name> <ref>` can resolve it.
pub fn resolve_default_from_ref(current_branch: &str) -> String {
    const PREFIX: &str = "HEAD detached at ";
    match current_branch.strip_prefix(PREFIX) {
        Some(hash) => hash.trim().to_string(),
        None => current_branch.to_string(),
    }
}

/// `Ok(trimmed message)` or `Err(reason)`.
pub fn validate_commit_message(raw: &str, staged_count: usize) -> Result<String, String> {
    let msg = raw.trim();
    if msg.is_empty() {
        return Err("Enter a commit message".to_string());
    }
    if staged_count == 0 {
        return Err("Nothing staged to commit".to_string());
    }
    Ok(msg.to_string())
}

/// [`labonair_util::time::ago`] of a commit timestamp (unix seconds).
pub fn short_relative(ts: i64) -> String {
    labonair_util::time::ago(ts, labonair_util::time::now_secs())
}

/// Single-letter badge for a file entry (`M`, `A`, `D`, `R`, `C`, `U`, `?`).
pub fn status_letter(f: &FileStatus, untracked: bool) -> char {
    if untracked {
        return '?';
    }
    if f.conflicted {
        return 'U';
    }
    let s = if f.index_status != '.' {
        f.index_status
    } else {
        f.worktree_status
    };
    if s == '.' {
        'M'
    } else {
        s
    }
}

pub(crate) fn github_pull_request_url(remote_url: &str, branch: &str) -> Option<String> {
    let path = if let Some(rest) = remote_url.strip_prefix("https://") {
        let (authority, path) = rest.split_once('/')?;
        let host = authority
            .rsplit_once('@')
            .map_or(authority, |(_, host)| host);
        if !matches!(host, "github.com" | "github.com:443") {
            return None;
        }
        path
    } else if let Some(rest) = remote_url.strip_prefix("ssh://") {
        let (authority, path) = rest.split_once('/')?;
        let host = authority
            .rsplit_once('@')
            .map_or(authority, |(_, host)| host);
        if !matches!(host, "github.com" | "github.com:22") {
            return None;
        }
        path
    } else {
        let (authority, path) = remote_url.split_once(':')?;
        let host = authority
            .rsplit_once('@')
            .map_or(authority, |(_, host)| host);
        if host != "github.com" {
            return None;
        }
        path
    };

    let path = path.trim_end_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let mut segments = path.split('/');
    let owner = segments.next()?;
    let repository = segments.next()?;
    if segments.next().is_some()
        || !valid_github_segment(owner)
        || !valid_github_segment(repository)
        || branch.is_empty()
    {
        return None;
    }

    Some(format!(
        "https://github.com/{owner}/{repository}/pull/new/{}",
        encode_url_path_segment(branch)
    ))
}

fn valid_github_segment(value: &str) -> bool {
    !value.is_empty()
        && value != "."
        && value != ".."
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

fn encode_url_path_segment(value: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(char::from(byte));
        } else {
            encoded.push('%');
            encoded.push(char::from(HEX[(byte >> 4) as usize]));
            encoded.push(char::from(HEX[(byte & 0x0f) as usize]));
        }
    }
    encoded
}

/// The file's base name is the primary label; the row's `secondary` text and
/// tooltip retain the full path.
pub(crate) fn short_path(path: &str) -> String {
    path.rsplit('/').next().unwrap_or(path).to_string()
}

/// The directory portion of a repo-relative path (`""` for a top-level file) —
/// the muted secondary line that keeps the complete path visible in flat view.
pub(crate) fn dir_prefix(path: &str) -> String {
    match path.rsplit_once('/') {
        Some((dir, _)) => dir.to_string(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commit_message_validation() {
        assert!(validate_commit_message("   ", 3).is_err());
        assert!(validate_commit_message("msg", 0).is_err());
        assert_eq!(validate_commit_message("  hi ", 1).unwrap(), "hi");
    }

    #[test]
    fn status_letter_cases() {
        let mk = |i: char, w: char, conflicted: bool| FileStatus {
            path: "f".into(),
            original_path: None,
            index_status: i,
            worktree_status: w,
            submodule: None,
            conflicted,
        };
        assert_eq!(status_letter(&mk('.', 'M', false), false), 'M');
        assert_eq!(status_letter(&mk('A', '.', false), false), 'A');
        assert_eq!(status_letter(&mk('U', 'U', true), false), 'U');
        assert_eq!(status_letter(&mk('.', '.', false), true), '?');
    }

    fn mk_branch(name: &str, remote: bool) -> Branch {
        Branch {
            name: name.into(),
            is_current: false,
            is_remote: remote,
            upstream: None,
            ahead: 0,
            behind: 0,
            author: None,
            committed_relative: None,
            subject: None,
        }
    }

    #[test]
    fn filter_branches_splits_by_kind_and_matches_case_insensitively() {
        let bs = vec![
            mk_branch("main", false),
            mk_branch("feature/Login", false),
            mk_branch("origin/main", true),
        ];
        let local = filter_branches(&bs, "", false);
        assert_eq!(local.len(), 2);
        let remote = filter_branches(&bs, "", true);
        assert_eq!(remote.len(), 1);
        let filtered = filter_branches(&bs, "login", false);
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].name, "feature/Login");
        assert!(filter_branches(&bs, "  ", false).len() == 2);
    }

    #[test]
    fn checkout_error_mapping() {
        assert!(
            map_checkout_error("error: Your local changes would be overwritten by checkout")
                .contains("Stash your changes first")
        );
        assert_eq!(
            map_checkout_error("boom"),
            "Could not checkout: boom".to_string()
        );
        assert!(is_unmerged_branch_error(
            "error: The branch 'x' is not fully merged."
        ));
        assert!(is_unmerged_branch_error(
            "error: The branch 'x' is not an ancestor of your current HEAD."
        ));
        assert!(!is_unmerged_branch_error("some other error"));
    }

    #[test]
    fn stash_message_and_conflict_helpers() {
        assert_eq!(stash_display_message("   "), "WIP");
        assert_eq!(stash_display_message("  fix bug "), "fix bug");
        assert!(is_stash_conflict_error(
            "CONFLICT (content): Merge conflict in a.txt"
        ));
        assert!(stash_conflict_message("CONFLICT in a.txt").contains("stash was kept"));
        assert_eq!(stash_conflict_message("plain error"), "plain error");
    }

    #[test]
    fn from_ref_unwraps_detached_head_label() {
        assert_eq!(resolve_default_from_ref("main"), "main");
        assert_eq!(
            resolve_default_from_ref("HEAD detached at a1b2c3d"),
            "a1b2c3d"
        );
    }

    #[test]
    fn short_path_is_basename_and_dir_prefix_is_the_rest() {
        assert_eq!(short_path("a.txt"), "a.txt");
        assert_eq!(short_path("src/a.txt"), "a.txt");
        assert_eq!(short_path("a/b/c/d.txt"), "d.txt");
        assert_eq!(dir_prefix("a.txt"), "");
        assert_eq!(dir_prefix("src/a.txt"), "src");
        assert_eq!(dir_prefix("a/b/c/d.txt"), "a/b/c");
    }
}
