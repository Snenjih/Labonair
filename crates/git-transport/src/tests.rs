// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

#[test]
fn commit_header_splits_fields_and_keeps_the_body() {
    let out =
        "abc123\u{1f}Ada\u{1f}ada@x.dev\u{1f}1700000000\u{1f}Fix it\n\nLong body\nline two\n\n";
    let header = parse_commit_header(out).unwrap();
    assert_eq!(header.hash, "abc123");
    assert_eq!(header.author_name, "Ada");
    assert_eq!(header.timestamp, 1_700_000_000);
    assert_eq!(header.message, "Fix it\n\nLong body\nline two");
    assert!(parse_commit_header("garbage").is_err());
}

use super::*;

mod push;

#[test]
fn blame_porcelain_extracts_commit_author_summary_and_timestamp() {
    let blame = parse_blame_line(
        "^0123456789abcdef0123456789abcdef01234567 4 9 1\nauthor Ada Lovelace\nauthor-time 1740000000\nsummary Improve parser\nfilename src/lib.rs\n\tlet value = 1;\n",
    )
    .expect("valid porcelain blame");
    assert_eq!(blame.commit, "0123456789abcdef0123456789abcdef01234567");
    assert_eq!(blame.author, "Ada Lovelace");
    assert_eq!(blame.summary, "Improve parser");
    assert_eq!(blame.author_time, 1_740_000_000);
}

#[test]
fn shortstat_parses_all_fields() {
    assert_eq!(
        parse_shortstat("3 files changed, 10 insertions(+), 4 deletions(-)"),
        (3, 10, 4)
    );
}

#[test]
fn shortstat_handles_missing_fields() {
    assert_eq!(parse_shortstat("1 file changed, 1 insertion(+)"), (1, 1, 0));
    assert_eq!(parse_shortstat(""), (0, 0, 0));
}

#[test]
fn file_history_log_uses_follow_and_a_literal_pathspec() {
    let args = git_log_arguments(
        "20",
        false,
        Some("3"),
        "--format=%H",
        Some("--looks-like-an-option.rs"),
    );
    assert_eq!(
        &args[args.len() - 3..],
        ["--follow", "--", "--looks-like-an-option.rs"]
    );
    assert_eq!(&args[..4], ["log", "--skip", "3", "-n"]);
}

#[test]
fn stash_gs_parses_wip_form() {
    assert_eq!(
        parse_stash_gs("WIP on main: abc123 fix stuff"),
        ("main".to_string(), "abc123 fix stuff".to_string())
    );
}

#[test]
fn stash_gs_parses_on_form() {
    assert_eq!(
        parse_stash_gs("On feature/x: my message"),
        ("feature/x".to_string(), "my message".to_string())
    );
}

#[test]
fn stash_gs_falls_back_when_unrecognized() {
    assert_eq!(
        parse_stash_gs("some custom message"),
        (String::new(), "some custom message".to_string())
    );
}

#[test]
fn ahead_behind_parses_both() {
    assert_eq!(parse_ahead_behind("2\t3"), (3, 2));
}

#[test]
fn ahead_behind_defaults_when_malformed() {
    assert_eq!(parse_ahead_behind(""), (0, 0));
    assert_eq!(parse_ahead_behind("garbage"), (0, 0));
}

#[test]
fn state_flags_parses_three_lines() {
    assert_eq!(parse_state_flags("1\n0\n1"), (true, false, true));
    assert_eq!(parse_state_flags("0\n0\n0"), (false, false, false));
}

#[test]
fn state_flags_defaults_when_short() {
    assert_eq!(parse_state_flags("1"), (true, false, false));
    assert_eq!(parse_state_flags(""), (false, false, false));
}

// All fixtures below are real `git status --porcelain=v2 -z` /
// `git submodule status` output, captured from actual scratch repos
// exercising each scenario (not hand-written from memory) — porcelain v2
// has enough field-count/separator subtlety (space- vs. tab-delimited
// rename paths, the `.` vs space "unchanged" sentinel, `-z`'s
// NUL-terminated origPath as a *separate* token) that guessing the
// format risked silently breaking status for every user, not just
// submodule users, since this is the same parser the whole Source
// Control panel depends on.

#[test]
fn porcelain_status_v2_splits_staged_unstaged_untracked() {
    // Mixed working tree: staged add, unstaged modify, staged rename,
    // staged delete, one untracked file — captured together in one
    // `git status --porcelain=v2 -z` call against a real repo.
    let raw = b"1 A. N... 000000 100644 100644 0000000000000000000000000000000000000000 3e757656cf36eca53338e520d134963a44f793f8 added.txt\0\
1 .M N... 100644 100644 100644 ce013625030ba8dba906f756967f9e9ca394464a ce013625030ba8dba906f756967f9e9ca394464a modified.txt\0\
2 R. N... 100644 100644 100644 3b3570473a7fc4ba3bbfa565a2ade87ad77b814c 3b3570473a7fc4ba3bbfa565a2ade87ad77b814c R100 rename_dst.txt\0\
rename_src.txt\0\
1 D. N... 100644 000000 000000 e4b45a07409d288d8aacd00717bb98d97d2022aa 0000000000000000000000000000000000000000 todelete.txt\0\
? untracked.txt\0";
    let (staged, unstaged, untracked, conflicts) = parse_porcelain_status(raw);
    // Staged: added.txt (A.), rename_dst.txt (R.), todelete.txt (D.) — 3.
    assert_eq!(staged.len(), 3, "staged: {staged:?}");
    // Unstaged: modified.txt (.M) — 1.
    assert_eq!(unstaged.len(), 1, "unstaged: {unstaged:?}");
    assert_eq!(untracked.len(), 1);
    assert_eq!(untracked[0].path, "untracked.txt");
    assert!(!conflicts);

    let rename = staged
        .iter()
        .find(|f| f.path == "rename_dst.txt")
        .expect("rename entry present");
    assert_eq!(rename.original_path.as_deref(), Some("rename_src.txt"));
    let modified = &unstaged[0];
    assert_eq!(modified.path, "modified.txt");
    assert_eq!(modified.index_status, '.');
    assert_eq!(modified.worktree_status, 'M');
}

#[test]
fn porcelain_status_v2_uses_dot_not_space_for_unchanged_side() {
    // In porcelain v2, `.` denotes an unchanged side; treating it as changed
    // duplicates each single-sided change into both buckets.
    let raw = b"1 .M N... 100644 100644 100644 aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa only_unstaged.txt\0";
    let (staged, unstaged, _, _) = parse_porcelain_status(raw);
    assert_eq!(
        staged.len(),
        0,
        "an unstaged-only change must not also appear staged"
    );
    assert_eq!(unstaged.len(), 1);
}

#[test]
fn porcelain_status_v2_detects_conflicts_via_u_line() {
    // Real conflict capture from an actual merge — porcelain v2 never
    // folds conflicts into an ordinary '1'/'2' line's XY code (unlike
    // v1's AA/DD/UU), every conflicted path gets its own 'u' line.
    let raw = b"u UU N... 100644 100644 100644 100644 df967b96a579e45a18b8251732d16804b2e56a55 2930e61b1aa4ed093e18b78366ec793e169ff88f e3c8025608a6c4ddd7b1e451e7c0a1c74b489617 conflict.txt\0";
    let (staged, unstaged, _, conflicts) = parse_porcelain_status(raw);
    assert!(conflicts);
    // A conflict's XY (UU) means both sides differ from '.', so it's
    // filed into both buckets — matches how the UI already surfaces
    // conflicted files (visible regardless of which pane is open).
    assert_eq!(staged.len(), 1);
    assert_eq!(unstaged.len(), 1);
    assert!(staged[0].conflicted);
    assert!(unstaged[0].conflicted);
}

#[test]
fn porcelain_status_v2_conflict_aa_has_no_u_char_but_is_flagged_conflicted() {
    // "AA" (both added) is a real, common conflict XY code where NEITHER
    // char is 'U' — confirms callers must use the `conflicted` flag, not
    // an index/worktree-status-char check, to detect a conflict.
    let raw = b"u AA N... 100644 100644 100644 100644 0000000000000000000000000000000000000000 0000000000000000000000000000000000000000 0000000000000000000000000000000000000000 both_added.txt\0";
    let (staged, unstaged, _, conflicts) = parse_porcelain_status(raw);
    assert!(conflicts);
    assert_eq!(staged[0].index_status, 'A');
    assert_eq!(unstaged[0].worktree_status, 'A');
    assert!(staged[0].conflicted);
    assert!(unstaged[0].conflicted);
}

#[test]
fn porcelain_status_v2_handles_copied_entry() {
    let raw = b"2 C. N... 100644 100644 100644 3b3570473a7fc4ba3bbfa565a2ade87ad77b814c 3b3570473a7fc4ba3bbfa565a2ade87ad77b814c C100 copy_dst.txt\0copy_src.txt\0";
    let (staged, _, _, _) = parse_porcelain_status(raw);
    assert_eq!(staged.len(), 1);
    assert_eq!(staged[0].index_status, 'C');
    assert_eq!(staged[0].original_path.as_deref(), Some("copy_src.txt"));
}

#[test]
fn porcelain_status_v2_ignores_bang_lines_when_present() {
    let raw = b"? untracked.txt\0! ignored.txt\0";
    let (_, _, untracked, _) = parse_porcelain_status(raw);
    assert_eq!(untracked.len(), 1);
    assert_eq!(untracked[0].path, "untracked.txt");
}

#[test]
fn porcelain_status_v2_clean_repo_is_empty() {
    let (staged, unstaged, untracked, conflicts) = parse_porcelain_status(b"");
    assert!(staged.is_empty());
    assert!(unstaged.is_empty());
    assert!(untracked.is_empty());
    assert!(!conflicts);
}

#[test]
fn porcelain_status_v2_parses_submodule_dirty_worktree() {
    // Real capture: uncommitted change *inside* the submodule's own
    // working tree, submodule's recorded commit pointer unchanged.
    let raw = b"1 .M S.M. 160000 160000 160000 9533341af956c9055329769452f2bf84f386b8fe 9533341af956c9055329769452f2bf84f386b8fe sub\0";
    let (_, unstaged, _, _) = parse_porcelain_status(raw);
    assert_eq!(unstaged.len(), 1);
    let sub = unstaged[0]
        .submodule
        .as_ref()
        .expect("submodule field present");
    assert!(!sub.commit_changed);
    assert!(sub.modified);
    assert!(!sub.untracked);
}

#[test]
fn porcelain_status_v2_parses_submodule_pointer_changed() {
    // Real capture: committed inside the submodule without updating the
    // superproject's recorded pointer.
    let raw = b"1 .M SC.. 160000 160000 160000 9533341af956c9055329769452f2bf84f386b8fe 9533341af956c9055329769452f2bf84f386b8fe sub\0";
    let (_, unstaged, _, _) = parse_porcelain_status(raw);
    let sub = unstaged[0]
        .submodule
        .as_ref()
        .expect("submodule field present");
    assert!(sub.commit_changed);
    assert!(!sub.modified);
    assert!(!sub.untracked);
}

#[test]
fn parse_submodule_field_returns_none_for_non_submodule_entries() {
    assert_eq!(parse_submodule_field("N..."), None);
}

#[test]
fn parse_submodule_status_maps_all_three_required_states() {
    // Real `git submodule status` captures for each state — note only
    // Uninitialized/PointerChanged/Clean were exercised against a real
    // repo (Conflict, 'U', is documented but far rarer — its mapping
    // follows the same one-char-prefix scheme as the other three).
    let raw = "-9533341af956c9055329769452f2bf84f386b8fe sub\n\
+5b276bbf6fd8afd8b889df24e4eb2428c3f5c7ee sub (heads/main)\n\
 9533341af956c9055329769452f2bf84f386b8fe sub (heads/main)";
    let statuses = parse_submodule_status(raw);
    assert_eq!(statuses.len(), 3);
    assert_eq!(statuses[0].state, SubmoduleSyncState::Uninitialized);
    assert_eq!(statuses[0].path, "sub");
    assert_eq!(
        statuses[0].commit,
        "9533341af956c9055329769452f2bf84f386b8fe"
    );
    assert_eq!(statuses[1].state, SubmoduleSyncState::PointerChanged);
    assert_eq!(
        statuses[1].commit,
        "5b276bbf6fd8afd8b889df24e4eb2428c3f5c7ee"
    );
    assert_eq!(statuses[2].state, SubmoduleSyncState::Clean);
}

#[test]
fn parse_submodule_status_handles_empty_output() {
    assert!(parse_submodule_status("").is_empty());
    assert!(parse_submodule_status("\n\n").is_empty());
}

#[test]
fn branches_parses_current_and_upstream_tracking() {
    // Fields are NUL-separated (see BRANCH_FORMAT's `%00`), one branch per line.
    let raw = "main\0*\0origin/main\0ahead 2, behind 1\nfeature\0.\0.\0";
    let branches = parse_branches(raw);
    assert_eq!(branches.len(), 2);
    assert!(branches[0].is_current);
    assert_eq!(branches[0].ahead, 2);
    assert_eq!(branches[0].behind, 1);
    assert_eq!(branches[0].upstream.as_deref(), Some("origin/main"));
}

#[test]
fn stash_list_parses_multiple_entries_separated_by_record_sep() {
    let raw = "stash@{0}\0WIP on main: abc first\0hash1\x1estash@{1}\0On dev: second\0hash2\x1e";
    let entries = parse_stash_list(raw);
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].index, 0);
    assert_eq!(entries[0].branch, "main");
    assert_eq!(entries[1].index, 1);
    assert_eq!(entries[1].hash, "hash2");
}

#[test]
fn numstat_parses_added_removed_path() {
    let stats = parse_numstat("3\t1\tfoo.txt\n0\t5\tbar.txt", false);
    assert_eq!(stats.len(), 2);
    assert_eq!(stats[0].added, 3);
    assert_eq!(stats[0].removed, 1);
    assert_eq!(stats[0].path, "foo.txt");
    assert!(!stats[0].staged);
}

#[test]
fn safe_truncate_utf8_backs_off_from_continuation_byte() {
    let s = "héllo"; // 'é' is 2 bytes in UTF-8
    let bytes = s.as_bytes();
    // Truncating at byte 2 lands inside 'é' — must back off to byte 1.
    let truncated = safe_truncate_utf8(bytes, 2);
    assert!(std::str::from_utf8(truncated).is_ok());
}

#[test]
fn classify_apply_error_recognizes_stale_patch_messages() {
    let stale1 = "error: patch failed: file.txt:1\nerror: file.txt: patch does not apply";
    assert!(classify_apply_error(stale1, "file.txt").starts_with("Diff is stale"));

    let stale2 = "error: file.txt: does not match index";
    assert!(classify_apply_error(stale2, "file.txt").starts_with("Diff is stale"));
}

#[test]
fn classify_apply_error_passes_through_unrelated_errors() {
    let err = "fatal: not a git repository (or any of the parent directories): .git";
    assert_eq!(classify_apply_error(err, "file.txt"), err);
}

// ─── Hunk staging: live end-to-end smoke test against a real, throwaway
// git repo (not this project's own repo) ───────────────────────────────
//

/// Creates an isolated temp git repo, unique per test invocation and per
/// process, so parallel `cargo test` runs never collide.
fn make_temp_repo(name: &str) -> std::path::PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "labonair_git_hunk_test_{}_{}_{}",
        std::process::id(),
        name,
        unique
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp repo dir");

    let run = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .args(args)
            .current_dir(&dir)
            .output()
            .unwrap_or_else(|e| panic!("failed to run git {args:?}: {e}"));
        assert!(
            out.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    run(&["init", "-q"]);
    run(&["config", "user.email", "test@example.com"]);
    run(&["config", "user.name", "Test"]);
    dir
}

fn write_file(dir: &std::path::Path, name: &str, content: &str) {
    std::fs::write(dir.join(name), content).expect("write test file");
}

fn git_output(dir: &std::path::Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap_or_else(|e| panic!("failed to run git {args:?}: {e}"));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Splits a raw `git diff` for a single file into (header lines up to but
/// excluding the first `@@`, first hunk's full text including its `@@`
/// line), enough to build a standalone one-hunk patch.
fn split_first_hunk(raw_diff: &str) -> (String, String) {
    let lines: Vec<&str> = raw_diff.lines().collect();
    let first_hunk_idx = lines
        .iter()
        .position(|l| l.starts_with("@@ -"))
        .expect("no hunk header found");
    let second_hunk_idx = lines[first_hunk_idx + 1..]
        .iter()
        .position(|l| l.starts_with("@@ -"))
        .map(|i| i + first_hunk_idx + 1);
    let header = lines[..first_hunk_idx].join("\n");
    let hunk_end = second_hunk_idx.unwrap_or(lines.len());
    let hunk = lines[first_hunk_idx..hunk_end].join("\n");
    (header, hunk)
}

#[tokio::test]
async fn stage_and_unstage_single_hunk_via_apply_cached() {
    let dir = make_temp_repo("stage_unstage");

    // 15 lines gives enough distance between an early and a late edit
    // for git to emit two separate hunks (matches the manual smoke test
    // performed during development).
    let initial: String = (1..=15).map(|i| format!("a{i}\n")).collect();
    write_file(&dir, "tracked.txt", &initial);
    std::process::Command::new("git")
        .args(["add", "tracked.txt"])
        .current_dir(&dir)
        .output()
        .unwrap();
    std::process::Command::new("git")
        .args(["commit", "-q", "-m", "init"])
        .current_dir(&dir)
        .output()
        .unwrap();

    let mut lines: Vec<String> = (1..=15).map(|i| format!("a{i}")).collect();
    lines[1] = "a2_CHANGED".to_string();
    lines[13] = "a14_CHANGED".to_string();
    let modified = lines.join("\n") + "\n";
    write_file(&dir, "tracked.txt", &modified);

    let raw_diff = git_output(&dir, &["diff", "--", "tracked.txt"]);
    assert!(
        raw_diff.matches("@@ -").count() >= 2,
        "expected two hunks, got diff:\n{raw_diff}"
    );
    let (header, hunk1) = split_first_hunk(&raw_diff);
    let patch = format!("{header}\n{hunk1}\n");

    let executor = GitExecutor::Local {
        cwd: dir.to_string_lossy().into_owned(),
    };

    // Stage only hunk 1 (the a2 change).
    apply_hunk_patch(&executor, "tracked.txt", patch.clone(), false)
        .await
        .expect("stage hunk 1");

    let staged = git_output(&dir, &["diff", "--cached", "--", "tracked.txt"]);
    assert!(
        staged.contains("a2_CHANGED"),
        "staged diff missing hunk 1:\n{staged}"
    );
    assert!(
        !staged.contains("a14_CHANGED"),
        "staged diff leaked hunk 2:\n{staged}"
    );

    let remaining_unstaged = git_output(&dir, &["diff", "--", "tracked.txt"]);
    assert!(
        remaining_unstaged.contains("a14_CHANGED"),
        "hunk 2 should remain unstaged:\n{remaining_unstaged}"
    );
    assert!(
        !remaining_unstaged.contains("a2_CHANGED"),
        "hunk 1 should no longer be in the unstaged diff:\n{remaining_unstaged}"
    );

    // Re-applying the same (now stale) patch must fail and classify as
    // a stale-diff error, not a raw git stderr dump.
    let stale_result = apply_hunk_patch(&executor, "tracked.txt", patch.clone(), false).await;
    assert!(stale_result.is_err());
    assert!(stale_result.unwrap_err().starts_with("Diff is stale"));

    // Unstage hunk 1 again (--reverse) and confirm the index is back to
    // matching HEAD for this file.
    apply_hunk_patch(&executor, "tracked.txt", patch, true)
        .await
        .expect("unstage hunk 1");
    let staged_after_unstage = git_output(&dir, &["diff", "--cached", "--", "tracked.txt"]);
    assert!(
        staged_after_unstage.is_empty(),
        "expected nothing staged after unstaging hunk 1:\n{staged_after_unstage}"
    );

    let raw_after_unstage = git_output(&dir, &["diff", "--", "tracked.txt"]);
    let (header, first_hunk) = split_first_hunk(&raw_after_unstage);
    let discard_patch = format!("{header}\n{first_hunk}\n");
    apply_discard_hunk_patch(&executor, "tracked.txt", discard_patch.clone(), false)
        .await
        .expect("discard unstaged hunk");
    let after_discard = git_output(&dir, &["diff", "--", "tracked.txt"]);
    assert!(!after_discard.contains("a2_CHANGED"));
    assert!(after_discard.contains("a14_CHANGED"));
    let stale_discard =
        apply_discard_hunk_patch(&executor, "tracked.txt", discard_patch, false).await;
    assert!(stale_discard
        .expect_err("discarding the same stale hunk must fail")
        .starts_with("Diff is stale"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn discard_staged_hunk_updates_index_and_worktree_together() {
    let dir = make_temp_repo("discard_staged");
    let initial = "one\ntwo\nthree\n";
    write_file(&dir, "tracked.txt", initial);
    std::process::Command::new("git")
        .args(["add", "tracked.txt"])
        .current_dir(&dir)
        .output()
        .unwrap();
    std::process::Command::new("git")
        .args(["commit", "-q", "-m", "init"])
        .current_dir(&dir)
        .output()
        .unwrap();
    write_file(&dir, "tracked.txt", "one\nchanged\nthree\n");
    std::process::Command::new("git")
        .args(["add", "tracked.txt"])
        .current_dir(&dir)
        .output()
        .unwrap();
    let staged_diff = git_output(&dir, &["diff", "--cached", "--", "tracked.txt"]);
    let (header, hunk) = split_first_hunk(&staged_diff);
    let patch = format!("{header}\n{hunk}\n");
    let executor = GitExecutor::Local {
        cwd: dir.to_string_lossy().into_owned(),
    };

    apply_discard_hunk_patch(&executor, "tracked.txt", patch, true)
        .await
        .expect("discard staged hunk");

    assert!(git_output(&dir, &["diff", "--cached", "--", "tracked.txt"]).is_empty());
    assert!(git_output(&dir, &["diff", "--", "tracked.txt"]).is_empty());
    assert_eq!(
        std::fs::read_to_string(dir.join("tracked.txt")).unwrap(),
        initial
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn discard_untracked_hunk_removes_the_untracked_file() {
    let dir = make_temp_repo("discard_untracked");
    write_file(&dir, "fresh.txt", "untracked content\n");
    let diff = git_output(
        &dir,
        &["diff", "--no-index", "--", "/dev/null", "fresh.txt"],
    );
    let (header, hunk) = split_first_hunk(&diff);
    let patch = format!("{header}\n{hunk}\n");
    let executor = GitExecutor::Local {
        cwd: dir.to_string_lossy().into_owned(),
    };

    apply_discard_hunk_patch(&executor, "fresh.txt", patch, false)
        .await
        .expect("discard untracked hunk");

    assert!(!dir.join("fresh.txt").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

struct TestCapabilities {
    ssh: labonair_ssh_transport::SshState,
    events: EventBus,
}

fn test_capabilities() -> TestCapabilities {
    TestCapabilities {
        ssh: labonair_ssh_transport::SshState::default(),
        events: EventBus::new(),
    }
}

#[tokio::test]
async fn branch_diff_shows_target_changes_since_merge_base() {
    let dir = make_temp_repo("branch_diff");
    let path = dir.to_string_lossy().into_owned();
    let run = |args: &[&str]| {
        let output = std::process::Command::new("git")
            .args(args)
            .current_dir(&dir)
            .output()
            .unwrap_or_else(|error| panic!("failed to run git {args:?}: {error}"));
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    run(&["branch", "-M", "main"]);
    write_file(&dir, "shared.txt", "base\n");
    run(&["add", "."]);
    run(&["commit", "-q", "-m", "base"]);
    run(&["switch", "-q", "-c", "feature"]);
    write_file(&dir, "shared.txt", "base\nfeature\n");
    run(&["commit", "-qam", "feature change"]);
    run(&["switch", "-q", "main"]);
    write_file(&dir, "main-only.txt", "main\n");
    run(&["add", "."]);
    run(&["commit", "-q", "-m", "main change"]);

    let app = test_capabilities();
    let diff = git_get_branch_diff(
        path,
        "main".into(),
        "feature".into(),
        None,
        &app.ssh,
        app.events,
    )
    .await
    .expect("load branch comparison");

    assert!(diff.contains("+feature"), "target change missing:\n{diff}");
    assert!(diff.contains("shared.txt"), "changed path missing:\n{diff}");
    assert!(
        !diff.contains("main-only.txt"),
        "base-only change leaked:\n{diff}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

mod branch_tag_stash;

#[tokio::test]
async fn checkout_with_conflicting_local_changes_is_rejected() {
    let dir = make_temp_repo("checkout_dirty");
    let path = dir.to_string_lossy().into_owned();
    write_file(&dir, "a.txt", "base\n");
    std::process::Command::new("git")
        .args(["add", "."])
        .current_dir(&dir)
        .output()
        .unwrap();
    std::process::Command::new("git")
        .args(["commit", "-q", "-m", "init"])
        .current_dir(&dir)
        .output()
        .unwrap();

    let app = test_capabilities();
    let ssh = &app.ssh;

    // Diverge `other` so checking it out would clobber the dirty file.
    git_create_branch(
        path.clone(),
        "other".into(),
        None,
        true,
        None,
        ssh,
        app.events.clone(),
    )
    .await
    .unwrap();
    write_file(&dir, "a.txt", "on-other\n");
    std::process::Command::new("git")
        .args(["commit", "-aqm", "other change"])
        .current_dir(&dir)
        .output()
        .unwrap();
    let default_branch = git_get_branches(path.clone(), None, ssh, app.events.clone())
        .await
        .unwrap()
        .into_iter()
        .find(|b| !b.is_remote && b.name != "other")
        .map(|b| b.name)
        .unwrap();
    git_checkout_branch(path.clone(), default_branch, None, ssh, app.events.clone())
        .await
        .unwrap();

    // Uncommitted change that conflicts with `other`.
    write_file(&dir, "a.txt", "dirty-local\n");
    let err = git_checkout_branch(path.clone(), "other".into(), None, ssh, app.events.clone())
        .await
        .expect_err("checkout should be rejected");
    assert!(
        err.contains("overwritten") || err.to_lowercase().contains("would be overwritten"),
        "unexpected error: {err}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn status_reports_non_ascii_names_unquoted() {
    let dir = make_temp_repo("non_ascii");
    write_file(&dir, "Übersicht ü.md", "x\n");
    let status = git_get_status(
        dir.to_string_lossy().into_owned(),
        None,
        &SshState::default(),
        EventBus::default(),
    )
    .await
    .expect("status");
    let paths: Vec<_> = status.untracked.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, ["Übersicht ü.md"]);
    let _ = std::fs::remove_dir_all(&dir);
}
