// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Pure parsers and formatters for git output, shared by the local and remote paths.

use labonair_git::{
    Branch, FileDiffStat, FileStatus, GitBlameLine, StashEntry, SubmoduleState, SubmoduleStatus,
    SubmoduleSyncState,
};

// ─── Pure parsers (shared by the standalone commands and the bundle) ──────────

pub(super) fn parse_shortstat(s: &str) -> (u32, u32, u32) {
    let mut files = 0u32;
    let mut ins = 0u32;
    let mut del = 0u32;
    for part in s.split(',') {
        let part = part.trim();
        if part.contains("file") {
            files = part
                .split_whitespace()
                .next()
                .unwrap_or("0")
                .parse()
                .unwrap_or(0);
        } else if part.contains("insertion") {
            ins = part
                .split_whitespace()
                .next()
                .unwrap_or("0")
                .parse()
                .unwrap_or(0);
        } else if part.contains("deletion") {
            del = part
                .split_whitespace()
                .next()
                .unwrap_or("0")
                .parse()
                .unwrap_or(0);
        }
    }
    (files, ins, del)
}

/// Parses the 4-character `<sub>` field of a v2 status entry ("N..." for a
/// non-submodule entry, "S<c><m><u>" for a submodule) into a `SubmoduleState`,
/// or `None` when the entry isn't a submodule at all.
pub(super) fn parse_submodule_field(sub: &str) -> Option<SubmoduleState> {
    let mut chars = sub.chars();
    if chars.next() != Some('S') {
        return None;
    }
    Some(SubmoduleState {
        commit_changed: chars.next() == Some('C'),
        modified: chars.next() == Some('M'),
        untracked: chars.next() == Some('U'),
    })
}

/// Builds a `FileStatus` from a shared `<XY> <sub> ... <path>` entry and
/// files it into the staged/unstaged buckets.
///
/// Critical v1-vs-v2 difference: v1's short-format XY used a *space* to mean
/// "unchanged on this side"; v2 uses `.` instead (space is not a
/// meaningful value here at all). Checking `!= ' '` against v2 output would
/// treat every untouched side as changed and duplicate every unstaged-only
/// entry into the staged bucket too (and vice versa) — so bucket membership
/// below is gated on `!= '.'`, not `!= ' '`.
pub(super) fn push_status_entry(
    xy: &str,
    sub: &str,
    path: &str,
    original_path: Option<String>,
    conflicted: bool,
    staged: &mut Vec<FileStatus>,
    unstaged: &mut Vec<FileStatus>,
) {
    let mut chars = xy.chars();
    let x = chars.next().unwrap_or('.');
    let y = chars.next().unwrap_or('.');

    let fs = FileStatus {
        path: path.to_string(),
        original_path,
        index_status: x,
        worktree_status: y,
        submodule: parse_submodule_field(sub),
        conflicted,
    };

    if x != '.' {
        staged.push(fs.clone());
    }
    if y != '.' {
        unstaged.push(fs);
    }
}

/// Parses `git status --porcelain=v2 -z` NUL-terminated output into the
/// staged/unstaged/untracked buckets `GitStatus` exposes.
///
/// v2 defines three tracked-entry line types (mixed in undefined order) plus
/// untracked/ignored lines — see `git-status(1)` "Porcelain Format Version
/// 2":
///   - Ordinary:        `1 <XY> <sub> <mH> <mI> <mW> <hH> <hI> <path>`
///   - Renamed/copied:  `2 <XY> <sub> <mH> <mI> <mW> <hH> <hI> <X><score> <path>`,
///     immediately followed — as a *separate* NUL-terminated token when `-z`
///     is used (a tab-joined suffix on the SAME token only in the non-`-z`
///     form we don't use here) — by `<origPath>`.
///   - Unmerged:        `u <XY> <sub> <m1> <m2> <m3> <mW> <h1> <h2> <h3> <path>`
///   - Untracked:       `? <path>` (single `?`, unlike v1's doubled `??`)
///   - Ignored:         `! <path>` (not requested — our invocation omits
///     `--ignored` — but tolerated
///     here rather than mis-parsed if it ever shows up).
///
/// Unlike v1, conflicts are never folded into an ordinary entry's XY code
/// (there is no v2 equivalent of v1's "UU"/"AA"/"DD" ordinary-line encoding)
/// — every conflicted path gets its own dedicated `u` line instead, which is
/// the sole source of `has_conflicts` below.
pub(super) fn parse_porcelain_status(
    raw: &[u8],
) -> (Vec<FileStatus>, Vec<FileStatus>, Vec<FileStatus>, bool) {
    let raw_str = String::from_utf8_lossy(raw);
    let tokens: Vec<&str> = raw_str.split('\0').collect();

    let mut staged: Vec<FileStatus> = Vec::new();
    let mut unstaged: Vec<FileStatus> = Vec::new();
    let mut untracked: Vec<FileStatus> = Vec::new();
    let mut has_conflicts = false;

    let mut i = 0;
    while i < tokens.len() {
        let token = tokens[i];
        if token.is_empty() {
            i += 1;
            continue;
        }

        match token.as_bytes()[0] {
            b'1' => {
                // "1 XY sub mH mI mW hH hI path" — 9 space-separated fields,
                // splitn keeps a path containing spaces intact in the tail.
                let fields: Vec<&str> = token.splitn(9, ' ').collect();
                if fields.len() == 9 {
                    push_status_entry(
                        fields[1],
                        fields[2],
                        fields[8],
                        None,
                        false,
                        &mut staged,
                        &mut unstaged,
                    );
                }
            }
            b'2' => {
                // "2 XY sub mH mI mW hH hI Xscore path" — 10 fields; origPath
                // is the NEXT NUL-terminated token (this uses -z).
                let fields: Vec<&str> = token.splitn(10, ' ').collect();
                if fields.len() == 10 {
                    let orig_path = tokens
                        .get(i + 1)
                        .map(|s| s.to_string())
                        .filter(|s| !s.is_empty());
                    i += 1;
                    push_status_entry(
                        fields[1],
                        fields[2],
                        fields[9],
                        orig_path,
                        false,
                        &mut staged,
                        &mut unstaged,
                    );
                }
            }
            b'u' => {
                // "u XY sub m1 m2 m3 mW h1 h2 h3 path" — 11 fields.
                let fields: Vec<&str> = token.splitn(11, ' ').collect();
                if fields.len() == 11 {
                    has_conflicts = true;
                    push_status_entry(
                        fields[1],
                        fields[2],
                        fields[10],
                        None,
                        true,
                        &mut staged,
                        &mut unstaged,
                    );
                }
            }
            b'?' => {
                if let Some((_, path)) = token.split_once(' ') {
                    untracked.push(FileStatus {
                        path: path.to_string(),
                        original_path: None,
                        index_status: '?',
                        worktree_status: '?',
                        submodule: None,
                        conflicted: false,
                    });
                }
            }
            b'!' => {
                // Ignored entries: no bucket in `GitStatus` (same as v1,
                // which never surfaced them either) — skip.
            }
            _ => {}
        }

        i += 1;
    }

    (staged, unstaged, untracked, has_conflicts)
}

/// Parses `git submodule status` output. Each line is
/// `[-+U ]<sha1> <path>( (<describe>))?` where the leading character (`-`,
/// `+`, `U`, or a plain space) is the ONLY signal that distinguishes an
/// uninitialized submodule from every other state — see `SubmoduleSyncState`.
pub(super) fn parse_submodule_status(output: &str) -> Vec<SubmoduleStatus> {
    let mut result = Vec::new();
    for line in output.lines() {
        if line.is_empty() {
            continue;
        }
        let (state, rest) = match line.chars().next() {
            Some('-') => (SubmoduleSyncState::Uninitialized, &line[1..]),
            Some('+') => (SubmoduleSyncState::PointerChanged, &line[1..]),
            Some('U') => (SubmoduleSyncState::Conflict, &line[1..]),
            Some(' ') => (SubmoduleSyncState::Clean, &line[1..]),
            _ => (SubmoduleSyncState::Clean, line),
        };

        let mut parts = rest.splitn(2, ' ');
        let commit = parts.next().unwrap_or_default().to_string();
        let path_and_describe = parts.next().unwrap_or_default();
        // Strip the optional trailing " (<describe>)" suffix.
        let path = path_and_describe
            .split(" (")
            .next()
            .unwrap_or(path_and_describe)
            .trim()
            .to_string();

        if path.is_empty() || commit.is_empty() {
            continue;
        }
        result.push(SubmoduleStatus {
            path,
            commit,
            state,
        });
    }
    result
}

/// Parses `<behind>\t<ahead>` from `git rev-list --count --left-right`.
pub(super) fn parse_ahead_behind(s: &str) -> (u32, u32) {
    let s = s.trim();
    let parts: Vec<&str> = s.split('\t').collect();
    if parts.len() == 2 {
        let behind: u32 = parts[0].parse().unwrap_or(0);
        let ahead: u32 = parts[1].parse().unwrap_or(0);
        (ahead, behind)
    } else {
        (0, 0)
    }
}

/// Parses the three `1`/`0` marker-check lines (MERGE_HEAD, rebase-merge or
/// rebase-apply, CHERRY_PICK_HEAD) emitted by the shared marker-check script.
pub(super) fn parse_state_flags(s: &str) -> (bool, bool, bool) {
    let mut lines = s.lines().map(|l| l.trim() == "1");
    let merge = lines.next().unwrap_or(false);
    let rebase = lines.next().unwrap_or(false);
    let cherry = lines.next().unwrap_or(false);
    (merge, rebase, cherry)
}

pub(super) const MAX_DIFF_BYTES: usize = 200 * 1024;

/// The shell snippet used to answer "is a merge/rebase/cherry-pick in
/// progress" — expressed as `test -f`/`test -d` marker checks so it works
/// identically whether run locally (direct filesystem access) or on a
/// remote host (no `Path::exists()` available there, only shell tests).
pub(super) const STATE_FLAGS_SCRIPT: &str = r#"GITDIR=$(git rev-parse --git-dir 2>/dev/null)
test -f "$GITDIR/MERGE_HEAD" && echo 1 || echo 0
test -d "$GITDIR/rebase-merge" -o -d "$GITDIR/rebase-apply" && echo 1 || echo 0
test -f "$GITDIR/CHERRY_PICK_HEAD" && echo 1 || echo 0"#;

/// Parses `git branch -a --format=<BRANCH_FORMAT>`. Fields are NUL-separated
/// (not `|`) because `%(subject)` is free text that can legitimately contain
/// any character, including a literal `|` — matching the `%x00`-separator
/// convention already used by `git_get_log`'s format below.
pub(super) fn parse_branches(output: &str) -> Vec<Branch> {
    let mut branches: Vec<Branch> = Vec::new();

    for line in output.lines() {
        if line.is_empty() {
            continue;
        }
        let parts: Vec<&str> = line.splitn(7, '\0').collect();
        if parts.is_empty() {
            continue;
        }

        let name = parts[0].to_string();
        let is_current = parts.get(1).copied().unwrap_or("") == "*";
        let upstream_raw = parts.get(2).copied().unwrap_or("").to_string();
        let track_info = parts.get(3).copied().unwrap_or("");
        let author_raw = parts.get(4).copied().unwrap_or("").to_string();
        let committed_relative_raw = parts.get(5).copied().unwrap_or("").to_string();
        let subject_raw = parts.get(6).copied().unwrap_or("").to_string();

        let mut ahead: u32 = 0;
        let mut behind: u32 = 0;
        if !track_info.is_empty() {
            if let Some(pos) = track_info.find("ahead ") {
                let rest = &track_info[pos + 6..];
                let num_str: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
                ahead = num_str.parse().unwrap_or(0);
            }
            if let Some(pos) = track_info.find("behind ") {
                let rest = &track_info[pos + 7..];
                let num_str: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
                behind = num_str.parse().unwrap_or(0);
            }
        }

        let is_remote = name.starts_with("remotes/");
        let upstream = if upstream_raw.is_empty() {
            None
        } else {
            Some(upstream_raw)
        };
        // Branches with no commits yet (e.g. a freshly created orphan branch)
        // resolve these `%(...)` atoms to empty strings, not an error.
        let author = if author_raw.is_empty() {
            None
        } else {
            Some(author_raw)
        };
        let committed_relative = if committed_relative_raw.is_empty() {
            None
        } else {
            Some(committed_relative_raw)
        };
        let subject = if subject_raw.is_empty() {
            None
        } else {
            Some(subject_raw)
        };

        branches.push(Branch {
            name,
            is_current,
            is_remote,
            upstream,
            ahead,
            behind,
            author,
            committed_relative,
            subject,
        });
    }

    branches
}

pub(super) const BRANCH_FORMAT: &str = "%(refname:short)%00%(HEAD)%00%(upstream:short)%00%(upstream:track,nobracket)%00%(authorname)%00%(committerdate:relative)%00%(subject)";

/// Parses the `%gs` format field into (branch, message).
pub(super) fn parse_stash_gs(gs: &str) -> (String, String) {
    let rest = if let Some(r) = gs.strip_prefix("WIP on ") {
        r
    } else if let Some(r) = gs.strip_prefix("On ") {
        r
    } else {
        return (String::new(), gs.to_string());
    };
    if let Some(colon_pos) = rest.find(": ") {
        (
            rest[..colon_pos].to_string(),
            rest[colon_pos + 2..].to_string(),
        )
    } else {
        (rest.to_string(), String::new())
    }
}

/// Parses `git stash list --format=%gd%x00%gs%x00%H%x1e`.
pub(super) fn parse_stash_list(output: &str) -> Vec<StashEntry> {
    let mut entries: Vec<StashEntry> = Vec::new();
    for record in output.split('\x1e') {
        let record = record.trim();
        if record.is_empty() {
            continue;
        }
        let parts: Vec<&str> = record.splitn(3, '\x00').collect();
        if parts.len() < 3 {
            continue;
        }
        let ref_part = parts[0].trim();
        let index: u32 = ref_part
            .trim_start_matches("stash@{")
            .trim_end_matches('}')
            .parse()
            .unwrap_or(0);
        let (branch, message) = parse_stash_gs(parts[1]);
        let hash = parts[2].trim().to_string();
        entries.push(StashEntry {
            index,
            message,
            branch,
            hash,
        });
    }
    entries
}

pub(super) const STASH_FORMAT: &str = "%gd%x00%gs%x00%H%x1e";

pub(super) fn parse_tags(output: &str) -> Vec<String> {
    output
        .lines()
        .filter(|l| !l.is_empty())
        .map(|l| l.to_string())
        .collect()
}

pub(super) fn parse_numstat(output: &str, staged: bool) -> Vec<FileDiffStat> {
    output
        .lines()
        .filter_map(|line| {
            let parts: Vec<&str> = line.splitn(3, '\t').collect();
            if parts.len() < 3 {
                return None;
            }
            let added = parts[0].parse::<u32>().unwrap_or(0);
            let removed = parts[1].parse::<u32>().unwrap_or(0);
            let path = parts[2].to_string();
            Some(FileDiffStat {
                path,
                added,
                removed,
                staged,
            })
        })
        .collect()
}

/// Truncates a byte slice at a UTF-8 character boundary at or before `max` bytes.
pub(super) fn safe_truncate_utf8(bytes: &[u8], max: usize) -> &[u8] {
    if bytes.len() <= max {
        return bytes;
    }
    let mut end = max;
    while end > 0 && (bytes[end] & 0xC0) == 0x80 {
        end -= 1;
    }
    &bytes[..end]
}

pub(super) fn parse_blame_line(output: &str) -> Result<GitBlameLine, String> {
    let mut lines = output.lines();
    let header = lines
        .next()
        .ok_or_else(|| "Git blame returned no line attribution".to_string())?;
    let commit = header
        .split_whitespace()
        .next()
        .map(|value| value.trim_start_matches('^'))
        .filter(|value| value.len() >= 7 && value.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .ok_or_else(|| "Git blame returned an invalid commit id".to_string())?
        .to_string();
    let mut author = None;
    let mut summary = None;
    let mut author_time = None;
    for line in lines {
        if let Some(value) = line.strip_prefix("author ") {
            author = Some(value.to_string());
        } else if let Some(value) = line.strip_prefix("summary ") {
            summary = Some(value.to_string());
        } else if let Some(value) = line.strip_prefix("author-time ") {
            author_time = value.parse::<i64>().ok();
        } else if line.starts_with('\t') {
            break;
        }
    }
    Ok(GitBlameLine {
        commit,
        author: author.ok_or_else(|| "Git blame omitted the author".to_string())?,
        summary: summary.ok_or_else(|| "Git blame omitted the commit summary".to_string())?,
        author_time: author_time
            .ok_or_else(|| "Git blame omitted the author timestamp".to_string())?,
    })
}

pub(super) fn truncate_diff(stdout: &[u8], max: usize) -> String {
    if stdout.len() > max {
        let truncated = String::from_utf8_lossy(safe_truncate_utf8(stdout, max)).into_owned();
        format!("{truncated}\n\n[diff truncated — output exceeded the size limit]")
    } else {
        String::from_utf8_lossy(stdout).into_owned()
    }
}

/// `git apply --cached` fails with a "the patch doesn't match the index"
/// class of error when the file changed (was re-staged, amended, etc.)
/// since the diff the hunk patch was built from was fetched — surface a
/// clear, actionable message instead of git's raw stderr, which is written
/// for a terminal user, not a UI notification (e.g. `error: patch failed:
/// file.txt:1\nerror: file.txt: patch does not apply`).
pub(super) fn classify_apply_error(err: &str, file: &str) -> String {
    let lower = err.to_lowercase();
    if lower.contains("patch does not apply")
        || lower.contains("patch failed")
        || lower.contains("does not match index")
    {
        format!("Diff is stale for \"{file}\" — refresh and try again.")
    } else {
        err.to_string()
    }
}

pub(super) fn parse_commit_header(out: &str) -> Result<labonair_git::CommitHeader, String> {
    let mut fields = out.splitn(5, '\u{1f}');
    let (Some(hash), Some(name), Some(email), Some(time), Some(message)) = (
        fields.next(),
        fields.next(),
        fields.next(),
        fields.next(),
        fields.next(),
    ) else {
        return Err("unexpected `git show` output".to_string());
    };
    Ok(labonair_git::CommitHeader {
        hash: hash.trim().to_string(),
        author_name: name.to_string(),
        author_email: email.to_string(),
        timestamp: time
            .trim()
            .parse()
            .map_err(|_| "bad commit time".to_string())?,
        message: message.trim().to_string(),
    })
}
