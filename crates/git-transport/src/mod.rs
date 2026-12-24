// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

mod adapter;
mod executor;
mod parse;

use executor::{resolve_executor, GitExecutor, GIT_NOT_INSTALLED};
use labonair_events::EventBus;
use labonair_ssh_transport::net_error::is_network_error;
use labonair_ssh_transport::SshState;
use parse::*;

pub use adapter::{GitGraphTransportService, GitTransportService};
pub use labonair_git::{
    Branch, CommitInfo, CommitResult, FileDiffStat, FileStatus, GitBlameLine, GitStatus,
    StashEntry, SubmoduleState, SubmoduleStatus, SubmoduleSyncState, WorkspaceGitState,
};

// ─── Commands ─────────────────────────────────────────────────────────────────

/// Returns true if the given path is inside a git repository. `Err` is
/// reserved for cases where we couldn't actually determine that — the git
/// binary is missing, or the SSH/SFTP session is dead — so those aren't
/// mistaken for "not a git repo", which is a normal `Ok(false)`.
pub async fn git_is_repo(
    path: String,
    session_id: Option<String>,
    sftp_state: &SshState,
    events: EventBus,
) -> Result<bool, String> {
    let executor = resolve_executor(path, session_id, sftp_state.clone(), events.clone());
    match executor.run(&["rev-parse", "--git-dir"]).await {
        Ok(_) => Ok(true),
        Err(e) if e == GIT_NOT_INSTALLED || is_network_error(&e) => Err(e),
        Err(_) => Ok(false),
    }
}

/// Returns the repository root path.
pub async fn git_get_repo_root(
    path: String,
    session_id: Option<String>,
    sftp_state: &SshState,
    events: EventBus,
) -> Result<String, String> {
    let executor = resolve_executor(path, session_id, sftp_state.clone(), events.clone());
    executor.run(&["rev-parse", "--show-toplevel"]).await
}

/// Returns the full working tree status.
pub async fn git_get_status(
    path: String,
    session_id: Option<String>,
    sftp_state: &SshState,
    events: EventBus,
) -> Result<GitStatus, String> {
    let executor = resolve_executor(path, session_id, sftp_state.clone(), events.clone());
    let script = format!(
        "git status --porcelain=v2 -z\nprintf '\\x1d'\ngit rev-list --count --left-right '@{{upstream}}...HEAD' 2>/dev/null\nprintf '\\x1d'\n{STATE_FLAGS_SCRIPT}"
    );
    let (raw, _exit) = executor.run_shell_script(&script).await?;
    let sections: Vec<&[u8]> = raw.split(|b| *b == 0x1d).collect();
    let porcelain = sections.first().copied().unwrap_or(&[]);
    let ahead_behind_str = sections
        .get(1)
        .map(|b| String::from_utf8_lossy(b).into_owned())
        .unwrap_or_default();
    let flags_str = sections
        .get(2)
        .map(|b| String::from_utf8_lossy(b).into_owned())
        .unwrap_or_default();

    let (staged, unstaged, untracked, has_conflicts) = parse_porcelain_status(porcelain);
    let (ahead, behind) = parse_ahead_behind(&ahead_behind_str);
    let (merge_in_progress, rebase_in_progress, cherry_pick_in_progress) =
        parse_state_flags(&flags_str);

    Ok(GitStatus {
        staged,
        unstaged,
        untracked,
        has_conflicts,
        merge_in_progress,
        rebase_in_progress,
        cherry_pick_in_progress,
        ahead,
        behind,
    })
}

/// Returns the current branch name, or "HEAD detached at <hash>" if detached.
pub async fn git_get_current_branch(
    path: String,
    session_id: Option<String>,
    sftp_state: &SshState,
    events: EventBus,
) -> Result<String, String> {
    let executor = resolve_executor(path, session_id, sftp_state.clone(), events.clone());
    let branch = executor.run(&["branch", "--show-current"]).await?;
    if branch.is_empty() {
        let hash = executor.run(&["rev-parse", "--short", "HEAD"]).await?;
        Ok(format!("HEAD detached at {hash}"))
    } else {
        Ok(branch)
    }
}

/// Returns all branches (local and remote).
pub async fn git_get_branches(
    path: String,
    session_id: Option<String>,
    sftp_state: &SshState,
    events: EventBus,
) -> Result<Vec<Branch>, String> {
    let executor = resolve_executor(path, session_id, sftp_state.clone(), events.clone());
    let output = executor
        .run(&["branch", "-a", &format!("--format={BRANCH_FORMAT}")])
        .await?;
    Ok(parse_branches(&output))
}

/// Which file diff to produce; `context` is only read by
/// [`git_get_diff_with_context`].
#[derive(Debug, Clone)]
pub struct DiffRequest {
    pub path: String,
    pub file: String,
    pub staged: bool,
    pub ignore_whitespace: Option<bool>,
    pub is_untracked: Option<bool>,
    pub context: Option<u32>,
    pub session_id: Option<String>,
}

/// Returns the diff for a specific file, either staged or unstaged.
///
/// `is_untracked` files have nothing in the index to diff against, so a
/// plain `git diff` always returns empty — instead this diffs against
/// `/dev/null` with `--no-index` so the whole file shows up as additions.
/// `--no-index` exits 1 when the two sides differ (not just on error), so
/// that exit code is tolerated here rather than treated as a failure.
pub async fn git_get_diff(
    request: DiffRequest,
    sftp_state: &SshState,
    events: EventBus,
) -> Result<String, String> {
    git_get_diff_with_context(
        DiffRequest {
            context: None,
            ..request
        },
        sftp_state,
        events,
    )
    .await
}

/// [`git_get_diff`] with an explicit context size. `Some(n)` asks Git for `n`
/// lines of context around every change (a huge `n` yields the whole file as
/// one hunk) and raises the output cap accordingly.
pub async fn git_get_diff_with_context(
    request: DiffRequest,
    sftp_state: &SshState,
    events: EventBus,
) -> Result<String, String> {
    let DiffRequest {
        path,
        file,
        staged,
        ignore_whitespace,
        is_untracked,
        context,
        session_id,
    } = request;
    const MAX_FULL_DIFF_BYTES: usize = 2 * 1024 * 1024;
    let max_bytes = if context.is_some() {
        MAX_FULL_DIFF_BYTES
    } else {
        MAX_DIFF_BYTES
    };
    let executor = resolve_executor(path, session_id, sftp_state.clone(), events.clone());
    let context_arg = context.map(|n| format!("-U{n}"));

    let stdout = if is_untracked.unwrap_or(false) {
        let mut args: Vec<&str> = vec!["diff", "--no-index"];
        if let Some(arg) = &context_arg {
            args.push(arg);
        }
        if ignore_whitespace.unwrap_or(false) {
            args.push("-w");
        }
        args.push("--");
        args.push("/dev/null");
        args.push(&file);
        executor.run_raw_tolerant(&args, &[1]).await?
    } else {
        let mut args: Vec<&str> = if staged {
            vec!["diff", "--cached"]
        } else {
            vec!["diff"]
        };
        if let Some(arg) = &context_arg {
            args.push(arg);
        }
        if ignore_whitespace.unwrap_or(false) {
            args.push("-w");
        }
        args.push("--");
        args.push(&file);
        executor.run_raw(&args).await?
    };

    Ok(truncate_diff(&stdout, max_bytes))
}

/// Return Git's attribution for one one-based source line.
pub async fn git_get_blame_line(
    path: String,
    file: String,
    line: u32,
    session_id: Option<String>,
    sftp_state: &SshState,
    events: EventBus,
) -> Result<GitBlameLine, String> {
    if line == 0 {
        return Err("Git blame line numbers start at one".into());
    }
    let executor = resolve_executor(path, session_id, sftp_state.clone(), events.clone());
    let line_range = format!("{line},{line}");
    let output = executor
        .run(&["blame", "--line-porcelain", "-L", &line_range, "--", &file])
        .await?;
    parse_blame_line(&output)
}

/// Stages a specific file.
pub async fn git_stage_file(
    path: String,
    file: String,
    session_id: Option<String>,
    sftp_state: &SshState,
    events: EventBus,
) -> Result<(), String> {
    let executor = resolve_executor(path, session_id, sftp_state.clone(), events.clone());
    executor.run(&["add", "--", &file]).await.map(|_| ())
}

/// Unstages a specific file.
pub async fn git_unstage_file(
    path: String,
    file: String,
    session_id: Option<String>,
    sftp_state: &SshState,
    events: EventBus,
) -> Result<(), String> {
    let executor = resolve_executor(path, session_id, sftp_state.clone(), events.clone());
    executor
        .run(&["restore", "--staged", "--", &file])
        .await
        .map(|_| ())
}

/// Stages all changes (equivalent to `git add -A`).
pub async fn git_stage_all(
    path: String,
    session_id: Option<String>,
    sftp_state: &SshState,
    events: EventBus,
) -> Result<(), String> {
    let executor = resolve_executor(path, session_id, sftp_state.clone(), events.clone());
    executor.run(&["add", "-A"]).await.map(|_| ())
}

/// Unstages all staged changes. Falls back to `git rm --cached -r .` for
/// repositories with no commits yet.
pub async fn git_unstage_all(
    path: String,
    session_id: Option<String>,
    sftp_state: &SshState,
    events: EventBus,
) -> Result<(), String> {
    let executor = resolve_executor(path, session_id, sftp_state.clone(), events.clone());
    match executor.run(&["reset", "HEAD"]).await {
        Ok(_) => Ok(()),
        Err(_) => executor
            .run(&["rm", "--cached", "-r", "."])
            .await
            .map(|_| ()),
    }
}

/// Stages a single hunk by applying `hunk_patch_text`, a standalone one-hunk
/// unified-diff patch, directly to the index via `git apply --cached`. Never
/// touches the worktree.
pub async fn git_stage_hunk(
    path: String,
    file: String,
    hunk_patch_text: String,
    session_id: Option<String>,
    sftp_state: &SshState,
    events: EventBus,
) -> Result<(), String> {
    let executor = resolve_executor(path, session_id, sftp_state.clone(), events.clone());
    apply_hunk_patch(&executor, &file, hunk_patch_text, false).await
}

/// Unstages a single hunk — the reverse of `git_stage_hunk`, via `git apply
/// --cached --reverse`.
pub async fn git_unstage_hunk(
    path: String,
    file: String,
    hunk_patch_text: String,
    session_id: Option<String>,
    sftp_state: &SshState,
    events: EventBus,
) -> Result<(), String> {
    let executor = resolve_executor(path, session_id, sftp_state.clone(), events.clone());
    apply_hunk_patch(&executor, &file, hunk_patch_text, true).await
}

/// Discards one reviewed editor hunk from the worktree. A staged hunk uses
/// `git apply --index --reverse` so the index and worktree move back together;
/// an unstaged or untracked hunk only changes the worktree.
pub async fn git_discard_hunk(
    path: String,
    file: String,
    hunk_patch_text: String,
    staged: bool,
    session_id: Option<String>,
    sftp_state: &SshState,
    events: EventBus,
) -> Result<(), String> {
    let executor = resolve_executor(path, session_id, sftp_state.clone(), events.clone());
    apply_discard_hunk_patch(&executor, &file, hunk_patch_text, staged).await
}

/// Undo of [`git_discard_hunk`]: forward `git apply [--index]`.
pub async fn git_restore_hunk_undo(
    path: String,
    file: String,
    hunk_patch_text: String,
    staged: bool,
    session_id: Option<String>,
    sftp_state: &SshState,
    events: EventBus,
) -> Result<(), String> {
    let executor = resolve_executor(path, session_id, sftp_state.clone(), events.clone());
    let mut args: Vec<&str> = vec!["apply"];
    if staged {
        args.push("--index");
    }
    executor
        .run_with_stdin(&args, hunk_patch_text.into_bytes())
        .await
        .map_err(|error| classify_apply_error(&error, &file))
}

/// Shared `git apply --cached[--reverse]` dispatch for hunk stage/unstage.
async fn apply_hunk_patch(
    executor: &GitExecutor,
    file: &str,
    hunk_patch_text: String,
    reverse: bool,
) -> Result<(), String> {
    let mut args: Vec<&str> = vec!["apply", "--cached"];
    if reverse {
        args.push("--reverse");
    }
    executor
        .run_with_stdin(&args, hunk_patch_text.into_bytes())
        .await
        .map_err(|e| classify_apply_error(&e, file))
}

async fn apply_discard_hunk_patch(
    executor: &GitExecutor,
    file: &str,
    hunk_patch_text: String,
    staged: bool,
) -> Result<(), String> {
    let mut args: Vec<&str> = vec!["apply"];
    if staged {
        args.push("--index");
    }
    args.push("--reverse");
    executor
        .run_with_stdin(&args, hunk_patch_text.into_bytes())
        .await
        .map_err(|error| classify_apply_error(&error, file))
}

/// Discards worktree changes for a specific file.
pub async fn git_discard_file(
    path: String,
    file: String,
    session_id: Option<String>,
    sftp_state: &SshState,
    events: EventBus,
) -> Result<(), String> {
    let executor = resolve_executor(path, session_id, sftp_state.clone(), events.clone());
    executor.run(&["restore", "--", &file]).await.map(|_| ())
}

/// Discards all tracked changes (staged and unstaged) back to `HEAD`. Never
/// touches untracked files — see `git_clean_untracked` for those.
pub async fn git_discard_all(
    path: String,
    session_id: Option<String>,
    sftp_state: &SshState,
    events: EventBus,
) -> Result<(), String> {
    let executor = resolve_executor(path, session_id, sftp_state.clone(), events.clone());
    executor
        .run(&["checkout", "HEAD", "--", "."])
        .await
        .map(|_| ())
}

/// Deletes all untracked files and directories (`git clean -fd`). Respects
/// `.gitignore`: ignored files are left alone.
pub async fn git_clean_untracked(
    path: String,
    session_id: Option<String>,
    sftp_state: &SshState,
    events: EventBus,
) -> Result<(), String> {
    let executor = resolve_executor(path, session_id, sftp_state.clone(), events.clone());
    executor.run(&["clean", "-fd"]).await.map(|_| ())
}

/// Creates a commit with the given message. Supports `--amend`.
pub async fn git_commit(
    path: String,
    message: String,
    amend: bool,
    session_id: Option<String>,
    sftp_state: &SshState,
    events: EventBus,
) -> Result<CommitResult, String> {
    let executor = resolve_executor(path, session_id, sftp_state.clone(), events.clone());

    let mut args: Vec<&str> = vec!["commit"];
    if amend {
        args.push("--amend");
    }
    args.push("-m");
    args.push(&message);
    executor.run(&args).await?;

    let log = executor.run(&["log", "-1", "--format=%H|%s"]).await?;
    let mut parts = log.splitn(2, '|');
    let hash = parts.next().unwrap_or("").to_string();
    let subject = parts.next().unwrap_or("").to_string();

    Ok(CommitResult { hash, subject })
}

/// Pushes to a remote. Defaults to `origin` and current branch.
pub async fn git_push(
    path: String,
    remote: Option<String>,
    branch: Option<String>,
    force: bool,
    session_id: Option<String>,
    sftp_state: &SshState,
    events: EventBus,
) -> Result<String, String> {
    let executor = resolve_executor(path, session_id, sftp_state.clone(), events.clone());
    let remote_str = remote.unwrap_or_else(|| "origin".to_string());
    let mut args: Vec<&str> = vec!["push"];
    if force {
        args.push("--force-with-lease");
    }
    args.push(&remote_str);
    if let Some(ref b) = branch {
        args.push(b);
    }
    executor.run_merged(&args).await
}

/// Pulls from the configured upstream.
pub async fn git_pull(
    path: String,
    remote: Option<String>,
    session_id: Option<String>,
    sftp_state: &SshState,
    events: EventBus,
) -> Result<String, String> {
    let executor = resolve_executor(path, session_id, sftp_state.clone(), events.clone());
    match remote {
        Some(remote) => executor.run_merged(&["pull", &remote]).await,
        None => executor.run_merged(&["pull"]).await,
    }
}

/// Fetches from all remotes.
pub async fn git_fetch(
    path: String,
    remote: Option<String>,
    session_id: Option<String>,
    sftp_state: &SshState,
    events: EventBus,
) -> Result<String, String> {
    let executor = resolve_executor(path, session_id, sftp_state.clone(), events.clone());
    match remote {
        Some(remote) => executor.run_merged(&["fetch", &remote]).await,
        None => executor.run_merged(&["fetch", "--all"]).await,
    }
}

/// Aborts an in-progress merge, rebase, or cherry-pick.
pub async fn git_abort(
    path: String,
    session_id: Option<String>,
    sftp_state: &SshState,
    events: EventBus,
) -> Result<(), String> {
    let executor = resolve_executor(path, session_id, sftp_state.clone(), events.clone());
    let (raw, _exit) = executor.run_shell_script(STATE_FLAGS_SCRIPT).await?;
    let flags_str = String::from_utf8_lossy(&raw).into_owned();
    let (merge, rebase, cherry) = parse_state_flags(&flags_str);

    if merge {
        return executor.run(&["merge", "--abort"]).await.map(|_| ());
    }
    if rebase {
        return executor.run(&["rebase", "--abort"]).await.map(|_| ());
    }
    if cherry {
        return executor.run(&["cherry-pick", "--abort"]).await.map(|_| ());
    }
    Err("no merge, rebase, or cherry-pick in progress to abort".to_string())
}

/// Continues an in-progress merge, rebase, or cherry-pick (e.g. after
/// resolving conflicts).
pub async fn git_continue(
    path: String,
    session_id: Option<String>,
    sftp_state: &SshState,
    events: EventBus,
) -> Result<(), String> {
    let executor = resolve_executor(path, session_id, sftp_state.clone(), events.clone());
    let (raw, _exit) = executor.run_shell_script(STATE_FLAGS_SCRIPT).await?;
    let flags_str = String::from_utf8_lossy(&raw).into_owned();
    let (merge, rebase, cherry) = parse_state_flags(&flags_str);

    if merge {
        return executor.run(&["merge", "--continue"]).await.map(|_| ());
    }
    if rebase {
        return executor.run(&["rebase", "--continue"]).await.map(|_| ());
    }
    if cherry {
        return executor
            .run(&["cherry-pick", "--continue"])
            .await
            .map(|_| ());
    }
    Err("no merge, rebase, or cherry-pick in progress to continue".to_string())
}

/// Returns the commit log.
pub(crate) struct GitLogRequest {
    pub limit: Option<u32>,
    pub all_branches: bool,
    pub session_id: Option<String>,
    pub skip: Option<usize>,
    /// Relative pathspec; when present Git follows that file across renames.
    pub file: Option<String>,
}

pub(crate) async fn git_get_log(
    path: String,
    request: GitLogRequest,
    sftp_state: &SshState,
    events: EventBus,
) -> Result<Vec<CommitInfo>, String> {
    // Remote page size defaults lower than local's 500 — a single exec must
    // finish within the session's existing 15s timeout, and remote round-trip
    // + remote CPU cost is higher per commit than a local process.
    let default_limit = if request.session_id.is_some() {
        200
    } else {
        500
    };
    let n = request.limit.unwrap_or(default_limit).to_string();
    let skip_str = request.skip.map(|s| s.to_string());
    let format = "--format=%x1e%H%x00%P%x00%an%x00%ae%x00%at%x00%s%x00%D".to_string();

    let executor = resolve_executor(path, request.session_id, sftp_state.clone(), events.clone());

    let args = git_log_arguments(
        &n,
        request.all_branches,
        skip_str.as_deref(),
        &format,
        request.file.as_deref(),
    );

    let raw = executor.run(&args).await?;

    let mut commits: Vec<CommitInfo> = Vec::new();

    for record in raw.split('\x1e') {
        let record = record.trim_matches('\n').trim();
        if record.is_empty() {
            continue;
        }

        let (header, stat_part) = record.split_once('\n').unwrap_or((record, ""));

        let parts: Vec<&str> = header.splitn(7, '\x00').collect();
        if parts.len() < 7 {
            continue;
        }

        let hash = parts[0].to_string();
        let short_hash = hash.chars().take(7).collect();

        let parent_hashes: Vec<String> = parts[1]
            .split_whitespace()
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .collect();

        let author_name = parts[2].to_string();
        let author_email = parts[3].to_string();
        let timestamp: i64 = parts[4].parse().unwrap_or(0);
        let subject = parts[5].to_string();

        let refs_raw = parts[6];
        let refs: Vec<String> = refs_raw
            .split(',')
            .map(|r| r.trim())
            .filter(|r| !r.is_empty())
            .map(|r| {
                if let Some(stripped) = r.strip_prefix("HEAD -> ") {
                    stripped.to_string()
                } else if let Some(stripped) = r.strip_prefix("tag: ") {
                    stripped.to_string()
                } else {
                    r.to_string()
                }
            })
            .collect();

        let (files_changed, insertions, deletions) = parse_shortstat(stat_part.trim());

        commits.push(CommitInfo {
            hash,
            short_hash,
            parent_hashes,
            author_name,
            author_email,
            timestamp,
            subject,
            refs,
            files_changed,
            insertions,
            deletions,
        });
    }

    Ok(commits)
}

fn git_log_arguments<'a>(
    limit: &'a str,
    all_branches: bool,
    skip: Option<&'a str>,
    format: &'a str,
    file: Option<&'a str>,
) -> Vec<&'a str> {
    let mut args = vec!["log"];
    if all_branches {
        args.push("--all");
    }
    if let Some(skip) = skip {
        args.push("--skip");
        args.push(skip);
    }
    args.extend(["-n", limit, format, "--shortstat"]);
    if let Some(file) = file {
        args.extend(["--follow", "--", file]);
    }
    args
}

/// Returns numstat output for a single commit: `additions\tdeletions\tpath` per line.
pub async fn git_get_commit_numstat(
    path: String,
    hash: String,
    session_id: Option<String>,
    sftp_state: &SshState,
    events: EventBus,
) -> Result<String, String> {
    let executor = resolve_executor(path, session_id, sftp_state.clone(), events.clone());
    executor
        .run(&["show", "--numstat", "--format=", &hash])
        .await
}

/// Returns the push URL of the given remote (defaults to "origin").
pub async fn git_get_remote_url(
    path: String,
    remote: Option<String>,
    session_id: Option<String>,
    sftp_state: &SshState,
    events: EventBus,
) -> Result<String, String> {
    let executor = resolve_executor(path, session_id, sftp_state.clone(), events.clone());
    let r = remote.unwrap_or_else(|| "origin".to_string());
    executor.run(&["remote", "get-url", "--push", &r]).await
}

// ─── Branch Management ────────────────────────────────────────────────────────

pub async fn git_checkout_branch(
    path: String,
    branch: String,
    session_id: Option<String>,
    sftp_state: &SshState,
    events: EventBus,
) -> Result<(), String> {
    let executor = resolve_executor(path, session_id, sftp_state.clone(), events.clone());
    executor.run(&["checkout", &branch]).await.map(|_| ())
}

pub async fn git_create_branch(
    path: String,
    name: String,
    from_ref: Option<String>,
    checkout: bool,
    session_id: Option<String>,
    sftp_state: &SshState,
    events: EventBus,
) -> Result<(), String> {
    let executor = resolve_executor(path, session_id, sftp_state.clone(), events.clone());
    let mut args: Vec<&str> = if checkout {
        vec!["checkout", "-b", &name]
    } else {
        vec!["branch", &name]
    };
    if let Some(ref r) = from_ref {
        args.push(r);
    }
    executor.run(&args).await.map(|_| ())
}

pub async fn git_delete_branch(
    path: String,
    name: String,
    force: bool,
    session_id: Option<String>,
    sftp_state: &SshState,
    events: EventBus,
) -> Result<(), String> {
    let executor = resolve_executor(path, session_id, sftp_state.clone(), events.clone());
    let flag = if force { "-D" } else { "-d" };
    executor.run(&["branch", flag, &name]).await.map(|_| ())
}

pub async fn git_rename_branch(
    path: String,
    old_name: String,
    new_name: String,
    session_id: Option<String>,
    sftp_state: &SshState,
    events: EventBus,
) -> Result<(), String> {
    let executor = resolve_executor(path, session_id, sftp_state.clone(), events.clone());
    executor
        .run(&["branch", "-m", &old_name, &new_name])
        .await
        .map(|_| ())
}

// ─── Stash Commands ───────────────────────────────────────────────────────────

/// Resolves a stash commit hash to its current numeric index.
async fn find_stash_index_by_hash(executor: &GitExecutor, hash: &str) -> Result<u32, String> {
    let output = executor.run(&["stash", "list", "--format=%gd|%H"]).await?;
    for line in output.lines() {
        let parts: Vec<&str> = line.splitn(2, '|').collect();
        if parts.len() == 2 && parts[1].trim() == hash {
            let idx = parts[0]
                .trim_start_matches("stash@{")
                .trim_end_matches('}')
                .parse::<u32>()
                .unwrap_or(0);
            return Ok(idx);
        }
    }
    Err(format!(
        "stash entry '{}' no longer exists — it may have already been dropped",
        hash
    ))
}

pub async fn git_stash_push(
    path: String,
    message: Option<String>,
    include_untracked: Option<bool>,
    session_id: Option<String>,
    sftp_state: &SshState,
    events: EventBus,
) -> Result<(), String> {
    let executor = resolve_executor(path, session_id, sftp_state.clone(), events.clone());
    let mut args: Vec<&str> = vec!["stash", "push"];
    if include_untracked.unwrap_or(true) {
        args.push("--include-untracked");
    }
    if let Some(ref msg) = message {
        args.push("-m");
        args.push(msg);
    }
    executor.run(&args).await.map(|_| ())
}

pub async fn git_stash_list(
    path: String,
    session_id: Option<String>,
    sftp_state: &SshState,
    events: EventBus,
) -> Result<Vec<StashEntry>, String> {
    let executor = resolve_executor(path, session_id, sftp_state.clone(), events.clone());
    let output = executor
        .run(&["stash", "list", &format!("--format={STASH_FORMAT}")])
        .await?;
    Ok(parse_stash_list(&output))
}

pub async fn git_stash_pop(
    path: String,
    hash: String,
    session_id: Option<String>,
    sftp_state: &SshState,
    events: EventBus,
) -> Result<(), String> {
    let executor = resolve_executor(path, session_id, sftp_state.clone(), events.clone());
    let idx = find_stash_index_by_hash(&executor, &hash).await?;
    executor
        .run(&["stash", "pop", &format!("stash@{{{}}}", idx)])
        .await
        .map(|_| ())
}

pub async fn git_stash_apply(
    path: String,
    hash: String,
    session_id: Option<String>,
    sftp_state: &SshState,
    events: EventBus,
) -> Result<(), String> {
    let executor = resolve_executor(path, session_id, sftp_state.clone(), events.clone());
    let idx = find_stash_index_by_hash(&executor, &hash).await?;
    executor
        .run(&["stash", "apply", &format!("stash@{{{}}}", idx)])
        .await
        .map(|_| ())
}

pub async fn git_stash_drop(
    path: String,
    hash: String,
    session_id: Option<String>,
    sftp_state: &SshState,
    events: EventBus,
) -> Result<(), String> {
    let executor = resolve_executor(path, session_id, sftp_state.clone(), events.clone());
    let idx = find_stash_index_by_hash(&executor, &hash).await?;
    executor
        .run(&["stash", "drop", &format!("stash@{{{}}}", idx)])
        .await
        .map(|_| ())
}

// ─── Diff + Push Variants ─────────────────────────────────────────────────────

pub async fn git_get_commit_diff(
    path: String,
    hash: String,
    session_id: Option<String>,
    sftp_state: &SshState,
    events: EventBus,
) -> Result<String, String> {
    let executor = resolve_executor(path, session_id, sftp_state.clone(), events.clone());
    let stdout = executor
        .run_raw(&["show", "--format=", "--patch", &hash])
        .await?;
    Ok(truncate_diff(&stdout, MAX_DIFF_BYTES))
}

/// Working tree against `merge-base(base_ref, HEAD)`.
pub async fn git_get_diff_since(
    path: String,
    base_ref: String,
    session_id: Option<String>,
    sftp_state: &SshState,
    events: EventBus,
) -> Result<String, String> {
    let executor = resolve_executor(path, session_id, sftp_state.clone(), events.clone());
    let merge_base = executor.run(&["merge-base", &base_ref, "HEAD"]).await?;
    let merge_base = merge_base.trim();
    let stdout = executor
        .run_raw(&["diff", "--patch", merge_base, "--"])
        .await?;
    Ok(truncate_diff(&stdout, MAX_DIFF_BYTES))
}

/// Author, author time and full message of one commit.
pub async fn git_get_commit_header(
    path: String,
    hash: String,
    session_id: Option<String>,
    sftp_state: &SshState,
    events: EventBus,
) -> Result<labonair_git::CommitHeader, String> {
    let executor = resolve_executor(path, session_id, sftp_state.clone(), events.clone());
    let out = executor
        .run(&[
            "show",
            "-s",
            "--format=%H%x1f%an%x1f%ae%x1f%at%x1f%B",
            &hash,
        ])
        .await?;
    parse_commit_header(&out)
}

pub async fn git_get_stash_diff(
    path: String,
    hash: String,
    session_id: Option<String>,
    sftp_state: &SshState,
    events: EventBus,
) -> Result<String, String> {
    let executor = resolve_executor(path, session_id, sftp_state.clone(), events.clone());
    let stdout = executor
        .run_raw(&[
            "stash",
            "show",
            "--include-untracked",
            "--format=",
            "--patch",
            &hash,
        ])
        .await?;
    Ok(truncate_diff(&stdout, MAX_DIFF_BYTES))
}

pub async fn git_get_branch_diff(
    path: String,
    base: String,
    head: String,
    session_id: Option<String>,
    sftp_state: &SshState,
    events: EventBus,
) -> Result<String, String> {
    let executor = resolve_executor(path, session_id, sftp_state.clone(), events.clone());
    let comparison = format!("{base}...{head}");
    let stdout = executor.run_raw(&["diff", "--patch", &comparison]).await?;
    Ok(truncate_diff(&stdout, MAX_DIFF_BYTES))
}

// ─── Cherry-pick ──────────────────────────────────────────────────────────────

pub async fn git_cherry_pick(
    path: String,
    hash: String,
    session_id: Option<String>,
    sftp_state: &SshState,
    events: EventBus,
) -> Result<(), String> {
    let executor = resolve_executor(path, session_id, sftp_state.clone(), events.clone());
    executor.run(&["cherry-pick", &hash]).await.map(|_| ())
}

// ─── Tag Management ───────────────────────────────────────────────────────────

pub async fn git_get_tags(
    path: String,
    session_id: Option<String>,
    sftp_state: &SshState,
    events: EventBus,
) -> Result<Vec<String>, String> {
    let executor = resolve_executor(path, session_id, sftp_state.clone(), events.clone());
    let output = executor.run(&["tag", "--sort=-version:refname"]).await?;
    Ok(parse_tags(&output))
}

pub async fn git_create_tag(
    path: String,
    name: String,
    message: Option<String>,
    hash: Option<String>,
    session_id: Option<String>,
    sftp_state: &SshState,
    events: EventBus,
) -> Result<(), String> {
    let executor = resolve_executor(path, session_id, sftp_state.clone(), events.clone());
    let mut args: Vec<&str> = vec!["tag"];
    if let Some(ref msg) = message {
        args.push("-a");
        args.push(&name);
        if let Some(ref h) = hash {
            args.push(h);
        }
        args.push("-m");
        args.push(msg);
    } else {
        args.push(&name);
        if let Some(ref h) = hash {
            args.push(h);
        }
    }
    executor.run(&args).await.map(|_| ())
}

pub async fn git_delete_tag(
    path: String,
    name: String,
    session_id: Option<String>,
    sftp_state: &SshState,
    events: EventBus,
) -> Result<(), String> {
    let executor = resolve_executor(path, session_id, sftp_state.clone(), events.clone());
    executor.run(&["tag", "-d", &name]).await.map(|_| ())
}

pub async fn git_push_tag(
    path: String,
    name: String,
    remote: Option<String>,
    session_id: Option<String>,
    sftp_state: &SshState,
    events: EventBus,
) -> Result<String, String> {
    let executor = resolve_executor(path, session_id, sftp_state.clone(), events.clone());
    let remote_str = remote.unwrap_or_else(|| "origin".to_string());
    executor.run_merged(&["push", &remote_str, &name]).await
}

// ─── Diff Stats ───────────────────────────────────────────────────────────────

/// Bundles status + branches + stash + tags + diffstats into a single
/// invocation — see `WorkspaceGitState` for why this exists.
pub async fn git_get_workspace_state(
    path: String,
    session_id: Option<String>,
    sftp_state: &SshState,
    events: EventBus,
) -> Result<WorkspaceGitState, String> {
    let executor = resolve_executor(path, session_id, sftp_state.clone(), events.clone());

    let script = format!(
        "git status --porcelain=v2 -z\n\
         printf '\\x1d'\n\
         git branch -a --format='{BRANCH_FORMAT}'\n\
         printf '\\x1d'\n\
         git stash list --format='{STASH_FORMAT}'\n\
         printf '\\x1d'\n\
         git tag --sort=-version:refname\n\
         printf '\\x1d'\n\
         git diff --cached --numstat\n\
         printf '\\x1c'\n\
         git diff --numstat\n\
         printf '\\x1d'\n\
         git rev-list --count --left-right '@{{upstream}}...HEAD' 2>/dev/null\n\
         printf '\\x1d'\n\
         {STATE_FLAGS_SCRIPT}\n\
         printf '\\x1d'\n\
         git branch --show-current\n\
         printf '\\x1d'\n\
         git rev-parse --short HEAD 2>/dev/null\n\
         printf '\\x1d'\n\
         git submodule status 2>/dev/null"
    );

    let (raw, _exit) = executor.run_shell_script(&script).await?;
    let sections: Vec<&[u8]> = raw.split(|b| *b == 0x1d).collect();

    let porcelain = sections.first().copied().unwrap_or(&[]);
    let branches_str = sections
        .get(1)
        .map(|b| String::from_utf8_lossy(b).into_owned())
        .unwrap_or_default();
    let stash_str = sections
        .get(2)
        .map(|b| String::from_utf8_lossy(b).into_owned())
        .unwrap_or_default();
    let tags_str = sections
        .get(3)
        .map(|b| String::from_utf8_lossy(b).into_owned())
        .unwrap_or_default();
    let diffstats_raw = sections.get(4).copied().unwrap_or(&[]);
    let ahead_behind_str = sections
        .get(5)
        .map(|b| String::from_utf8_lossy(b).into_owned())
        .unwrap_or_default();
    let flags_str = sections
        .get(6)
        .map(|b| String::from_utf8_lossy(b).into_owned())
        .unwrap_or_default();
    let show_current_str = sections
        .get(7)
        .map(|b| String::from_utf8_lossy(b).into_owned())
        .unwrap_or_default();
    let short_hash_str = sections
        .get(8)
        .map(|b| String::from_utf8_lossy(b).into_owned())
        .unwrap_or_default();
    let submodule_status_str = sections
        .get(9)
        .map(|b| String::from_utf8_lossy(b).into_owned())
        .unwrap_or_default();

    let (staged, unstaged, untracked, has_conflicts) = parse_porcelain_status(porcelain);
    let (ahead, behind) = parse_ahead_behind(&ahead_behind_str);
    let (merge_in_progress, rebase_in_progress, cherry_pick_in_progress) =
        parse_state_flags(&flags_str);

    let status = GitStatus {
        staged,
        unstaged,
        untracked,
        has_conflicts,
        merge_in_progress,
        rebase_in_progress,
        cherry_pick_in_progress,
        ahead,
        behind,
    };

    let branches = parse_branches(&branches_str);
    // Same detached-HEAD-safe derivation as `git_get_current_branch`: `branch
    // --show-current` is empty while detached (it never invents a synthetic
    // branch name), unlike `git branch -a`'s `(HEAD detached at <hash>)`
    // entry, which `parse_branches` would otherwise surface as a bogus
    // "current" branch name.
    let show_current = show_current_str.trim();
    let current_branch = if !show_current.is_empty() {
        show_current.to_string()
    } else {
        let short_hash = short_hash_str.trim();
        if short_hash.is_empty() {
            String::new()
        } else {
            format!("HEAD detached at {short_hash}")
        }
    };
    let stash = parse_stash_list(&stash_str);
    let tags = parse_tags(&tags_str);

    let diffstats_parts: Vec<&[u8]> = diffstats_raw.splitn(2, |b| *b == 0x1c).collect();
    let staged_numstat = diffstats_parts
        .first()
        .map(|b| String::from_utf8_lossy(b).into_owned())
        .unwrap_or_default();
    let unstaged_numstat = diffstats_parts
        .get(1)
        .map(|b| String::from_utf8_lossy(b).into_owned())
        .unwrap_or_default();
    let mut diff_stats = parse_numstat(&staged_numstat, true);
    diff_stats.extend(parse_numstat(&unstaged_numstat, false));
    let submodules = parse_submodule_status(&submodule_status_str);

    Ok(WorkspaceGitState {
        status,
        branches,
        current_branch,
        stash,
        tags,
        diff_stats,
        submodules,
    })
}

/// Builds a POSIX-sh script that appends `entry` to a file at relative path
/// `rel_file` inside the repo (`.gitignore` or `.git/info/exclude`), unless
/// any of `dedup_against` already matches a line verbatim. Mirrors the local
/// codepath's "add a leading newline only if the file doesn't already end in
/// one" behavior. Used by the remote branch of both gitignore commands below
/// — `GitExecutor::run_shell_script` already handles arbitrary shell scripts
/// via `bash -lc`/`sh -c`, so no raw SFTP write code is needed here.
fn build_gitignore_append_script(rel_file: &str, entry: &str, dedup_against: &[&str]) -> String {
    let f_quoted = labonair_util::shell::quote(rel_file);
    let entry_quoted = labonair_util::shell::quote(entry);
    let dedup_checks: Vec<String> = dedup_against
        .iter()
        .map(|d| format!("grep -qxF -- {} \"$f\"", labonair_util::shell::quote(d)))
        .collect();
    format!(
        "f={f_quoted}; if [ -f \"$f\" ] && {{ {dedup}; }}; then exit 0; fi; \
         if [ -s \"$f\" ] && [ -n \"$(tail -c1 \"$f\")\" ]; then printf '\\n' >> \"$f\"; fi; \
         printf '%s\\n' {entry_quoted} >> \"$f\"",
        dedup = dedup_checks.join(" || "),
    )
}

pub async fn git_add_to_gitignore(
    path: String,
    file: String,
    session_id: Option<String>,
    sftp_state: &SshState,
    events: EventBus,
) -> Result<(), String> {
    let safe_file = file.replace(['\n', '\r', '\0'], "");
    if safe_file.is_empty() {
        return Err("file path cannot be empty".to_string());
    }
    let entry = format!("/{}", safe_file.trim_start_matches('/'));

    if session_id.is_none() {
        use std::fs::OpenOptions;
        use std::io::Write;

        let canonical = std::fs::canonicalize(&path).map_err(|e| format!("invalid path: {e}"))?;
        if !canonical.is_dir() {
            return Err(format!("not a directory: {path}"));
        }
        let gitignore_path = canonical.join(".gitignore");
        let existing = std::fs::read_to_string(&gitignore_path).unwrap_or_default();

        if existing
            .lines()
            .any(|l| l.trim() == entry.trim() || l.trim() == safe_file.trim())
        {
            return Ok(());
        }

        let mut f = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&gitignore_path)
            .map_err(|e| e.to_string())?;

        if !existing.is_empty() && !existing.ends_with('\n') {
            writeln!(f).map_err(|e| e.to_string())?;
        }
        writeln!(f, "{}", entry).map_err(|e| e.to_string())?;
        return Ok(());
    }

    let script = build_gitignore_append_script(".gitignore", &entry, &[&entry, &safe_file]);
    let executor = resolve_executor(path, session_id, sftp_state.clone(), events.clone());
    let (_, exit_code) = executor.run_shell_script(&script).await?;
    if exit_code != 0 {
        return Err(format!(
            "adding .gitignore entry failed (exit code {exit_code})"
        ));
    }
    Ok(())
}

pub async fn git_add_to_exclude(
    path: String,
    file: String,
    session_id: Option<String>,
    sftp_state: &SshState,
    events: EventBus,
) -> Result<(), String> {
    let safe_file = file.replace(['\n', '\r', '\0'], "");
    if safe_file.is_empty() {
        return Err("file path cannot be empty".to_string());
    }
    let entry = safe_file.trim_start_matches('/').to_string();

    if session_id.is_none() {
        use std::fs::OpenOptions;
        use std::io::Write;

        let canonical = std::fs::canonicalize(&path).map_err(|e| format!("invalid path: {e}"))?;
        let exclude_path = canonical.join(".git/info/exclude");
        let existing = std::fs::read_to_string(&exclude_path).unwrap_or_default();

        if existing.lines().any(|l| l.trim() == entry.trim()) {
            return Ok(());
        }

        let mut f = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&exclude_path)
            .map_err(|e| e.to_string())?;

        if !existing.is_empty() && !existing.ends_with('\n') {
            writeln!(f).map_err(|e| e.to_string())?;
        }
        writeln!(f, "{}", entry).map_err(|e| e.to_string())?;
        return Ok(());
    }

    let script = build_gitignore_append_script(".git/info/exclude", &entry, &[&entry]);
    let executor = resolve_executor(path, session_id, sftp_state.clone(), events.clone());
    let (_, exit_code) = executor.run_shell_script(&script).await?;
    if exit_code != 0 {
        return Err(format!(
            "adding .git/info/exclude entry failed (exit code {exit_code})"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
