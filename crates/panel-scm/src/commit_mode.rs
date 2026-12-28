// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! What a commit click does and when it is unavailable, derived from repository and staging state.

/// What a commit click will do, derived from repository and staging state.
/// This determines the commit button label.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum CommitMode {
    /// Commit exactly what is staged.
    CommitStaged,
    /// Nothing is staged but tracked files are dirty — `git commit -a`.
    CommitTracked,
    /// Replace the last commit (`--amend`).
    Amend,
}

impl CommitMode {
    pub(crate) fn label(self) -> &'static str {
        match self {
            CommitMode::CommitStaged => "Commit",
            CommitMode::CommitTracked => "Commit Tracked",
            CommitMode::Amend => "Amend",
        }
    }
}

impl CommitMode {
    /// Label for a narrow panel; the full label moves to the tooltip.
    pub(crate) fn short_label(self) -> &'static str {
        match self {
            CommitMode::CommitStaged => "Commit",
            CommitMode::CommitTracked => "Commit All",
            CommitMode::Amend => "Amend",
        }
    }
}

/// A repository-wide async operation currently in flight. Its identity is used
/// to show progress and disable the affected action without freezing the panel.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) enum RepoOperation {
    #[default]
    Idle,
    Fetching,
    Pulling,
    Pushing,
    /// Staging / discarding / branch / stash / tag mutation.
    Mutating,
}

impl RepoOperation {
    pub(crate) fn is_busy(self) -> bool {
        !matches!(self, RepoOperation::Idle)
    }

    /// Statusbar activity text; `None` for `Idle`.
    pub(crate) fn activity_message(self) -> Option<&'static str> {
        match self {
            RepoOperation::Idle => None,
            RepoOperation::Fetching => Some("Fetching\u{2026}"),
            RepoOperation::Pulling => Some("Pulling\u{2026}"),
            RepoOperation::Pushing => Some("Pushing\u{2026}"),
            RepoOperation::Mutating => Some("Updating repository\u{2026}"),
        }
    }
}

/// Why the commit action is unavailable, shown in the button tooltip.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum DisabledReason {
    NoMessage,
    NoChanges,
    Conflict,
    OperationInProgress,
}

impl DisabledReason {
    pub(crate) fn describe(self) -> &'static str {
        match self {
            DisabledReason::NoMessage => "Enter a commit message",
            DisabledReason::NoChanges => "Nothing to commit",
            DisabledReason::Conflict => "Resolve merge conflicts before committing",
            DisabledReason::OperationInProgress => "A Git operation is in progress",
        }
    }
}

/// Pure derivation of the commit mode. `amend` is the explicit user toggle;
/// otherwise a non-empty stage commits the index, and a clean index with dirty
/// tracked files commits those.
pub(crate) fn derive_commit_mode(
    amend: bool,
    staged_count: usize,
    tracked_dirty: bool,
) -> CommitMode {
    if amend {
        CommitMode::Amend
    } else if staged_count > 0 {
        CommitMode::CommitStaged
    } else if tracked_dirty {
        CommitMode::CommitTracked
    } else {
        CommitMode::CommitStaged
    }
}

/// Pure derivation of the disabled reason (`None` → the commit action is
/// enabled). Order matters: an in-flight op and unresolved conflicts block
/// regardless of message/stage state.
pub(crate) fn derive_disabled_reason(
    message_empty: bool,
    staged_count: usize,
    tracked_dirty: bool,
    has_conflicts: bool,
    op: RepoOperation,
    amend: bool,
) -> Option<DisabledReason> {
    if op.is_busy() {
        return Some(DisabledReason::OperationInProgress);
    }
    if has_conflicts {
        return Some(DisabledReason::Conflict);
    }
    if message_empty {
        return Some(DisabledReason::NoMessage);
    }
    // Amend can re-commit with nothing new staged; every other mode needs
    // something to commit.
    if !amend && staged_count == 0 && !tracked_dirty {
        return Some(DisabledReason::NoChanges);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commit_mode_derivation_covers_every_case() {
        // staged-only
        assert_eq!(
            derive_commit_mode(false, 3, false),
            CommitMode::CommitStaged
        );
        // tracked-only (nothing staged, tracked files dirty)
        assert_eq!(
            derive_commit_mode(false, 0, true),
            CommitMode::CommitTracked
        );
        // amend flag always wins
        assert_eq!(derive_commit_mode(true, 3, true), CommitMode::Amend);
        assert_eq!(derive_commit_mode(true, 0, false), CommitMode::Amend);
        // clean repo, no amend → still labelled Commit (button is disabled
        // separately via the disabled reason)
        assert_eq!(
            derive_commit_mode(false, 0, false),
            CommitMode::CommitStaged
        );
    }

    #[test]
    fn disabled_reason_derivation_covers_every_case() {
        use DisabledReason::*;
        // in-flight op blocks everything
        assert_eq!(
            derive_disabled_reason(false, 3, false, false, RepoOperation::Pushing, false),
            Some(OperationInProgress)
        );
        // conflicts block a commit
        assert_eq!(
            derive_disabled_reason(false, 3, false, true, RepoOperation::Idle, false),
            Some(Conflict)
        );
        // empty message
        assert_eq!(
            derive_disabled_reason(true, 3, false, false, RepoOperation::Idle, false),
            Some(NoMessage)
        );
        // empty repo — nothing staged, nothing tracked-dirty, not amending
        assert_eq!(
            derive_disabled_reason(false, 0, false, false, RepoOperation::Idle, false),
            Some(NoChanges)
        );
        // staged-only, message present → enabled
        assert_eq!(
            derive_disabled_reason(false, 2, false, false, RepoOperation::Idle, false),
            None
        );
        // tracked-only, message present → enabled
        assert_eq!(
            derive_disabled_reason(false, 0, true, false, RepoOperation::Idle, false),
            None
        );
        // amend with nothing new staged → still enabled (re-commit message)
        assert_eq!(
            derive_disabled_reason(false, 0, false, false, RepoOperation::Idle, true),
            None
        );
    }
}
