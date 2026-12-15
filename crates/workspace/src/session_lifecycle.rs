// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The single home of hosted-session lifecycle rules (ADR 0008, 0007).
//! Pure: the facts come from the caller, nothing here does I/O.
//!
//! | Event | Condition | Decision |
//! |---|---|---|
//! | Close tab/pane | exited | [`CloseAction::EndSession`] (acknowledge) |
//! | | live, still referenced by another tab/Space (a move) | [`CloseAction::KeepReferenced`] |
//! | | live, foreground job | [`CloseAction::EndSessionAfterConfirm`] |
//! | | live, nothing else holds it | [`CloseAction::EndSession`] |
//! | Close Space | another live lease remains | [`SpaceCloseAction::LeaveOnly`] (the Space keeps its panes) |
//! | | no live lease remains | [`SpaceCloseAction::LeaveAndDelete`] (tabs close as above) |
//! | Quit, crash, window close | | the app only disconnects; `general.serverLifetime` decides the server |
//! | `Quit and Stop All Sessions` | | [`QuitAction::StopAll`] |
//! | Restart for an update | as for Quit | same prompts; the app relaunches only if the quit goes through |
//! | Quit with a remote edit the server has not accepted | any settings | prompt naming the files |
//! | Quit prompt (`confirmQuitWithActiveSessions`) | setting off, or `serverLifetime` is `detached`, or no live session | no prompt (closes at once) |
//! | | `tiedToApp` and the window holds a live session | prompt (Quit anyway / Cancel); the server stops with the app |
//! | Restore a hosted pane | live session carries the pane tag | [`HostRestore::Attach`] |
//! | | no such session | [`HostRestore::Replay`] |
//! | Startup, unheld host session | exited | [`SweepPlan::ack`] |
//! | | live, owned by a persisted Space | left alone |
//! | | live, otherwise | [`SweepPlan::end`] (no session outlives its pane) |
//!
//! Restore order per pane: attach if the session is alive in the server, else
//! replay persisted scrollback into a fresh shell.

use std::collections::HashSet;

use labonair_terminal::BackgroundSession;

/// What is known about a hosted session when its pane closes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CloseFacts {
    /// The shell already exited (the pane shows its exit state).
    pub exited: bool,
    /// A persisted tab of another Space (or another tab) holds the session:
    /// the pane moved, it did not close.
    pub referenced_by_other_space: bool,
    /// A job other than the shell is running in it.
    pub foreground_running: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CloseAction {
    /// Another tab still holds the session (the pane moved): leave it running.
    KeepReferenced,
    /// End the session in the host (an exited one is acknowledged).
    EndSession,
    /// As [`Self::EndSession`], but a foreground job dies with it: ask first.
    EndSessionAfterConfirm,
}

pub(crate) fn close_action(f: &CloseFacts) -> CloseAction {
    // Nothing left to resume: the pane leaving acknowledges it, whatever a
    // Space still remembers (restore falls back to scrollback replay).
    if f.exited {
        return CloseAction::EndSession;
    }
    if f.referenced_by_other_space {
        return CloseAction::KeepReferenced;
    }
    if f.foreground_running {
        CloseAction::EndSessionAfterConfirm
    } else {
        CloseAction::EndSession
    }
}

/// Close Space (ADR 0007): the window always leaves; the Space is deleted
/// only when no other participant holds a live lease. The server decides
/// atomically (`WorkspaceLeave`) and reports the outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SpaceCloseAction {
    /// The Space survives for others; its panes and sessions stay.
    LeaveOnly,
    /// The Space is gone; its tabs close under [`close_action`].
    LeaveAndDelete,
}

impl SpaceCloseAction {
    pub(crate) fn from_deleted(deleted: bool) -> Self {
        if deleted {
            Self::LeaveAndDelete
        } else {
            Self::LeaveOnly
        }
    }
}

/// How the app ends (ADR 0008).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum QuitMode {
    /// Quit, crash or window close. Those paths (shell `on_window_should_close`)
    /// never call the host; the variant documents the table row and is
    /// exercised by the test.
    #[cfg_attr(
        not(test),
        allow(
            dead_code,
            reason = "only constructed by tests; documents the table row"
        )
    )]
    Normal,
    /// `Terminal: Quit and Stop All Sessions`.
    StopAllSessions,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum QuitAction {
    /// The app only disconnects; the server's lifetime decides.
    Disconnect,
    /// The host stops with all its sessions.
    StopAll,
}

pub(crate) fn quit_action(mode: QuitMode) -> QuitAction {
    match mode {
        QuitMode::Normal => QuitAction::Disconnect,
        QuitMode::StopAllSessions => QuitAction::StopAll,
    }
}

/// Whether the window-close/quit hook asks first (ADR 0007). Only when the
/// server stops with the app (`tied_to_app`) and a live session would end with
/// it; with a detached server quitting never ends a session.
pub(crate) fn quit_needs_confirmation(
    tied_to_app: bool,
    has_live_sessions: bool,
    setting: bool,
) -> bool {
    setting && tied_to_app && has_live_sessions
}

/// Why a close asks for confirmation; picks the dialog copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CloseReason {
    DirtyEditor,
    RunningJob,
    /// Space name and how many of its tabs ask for confirmation.
    CloseSpace(String, usize),
}

/// Dialog message and confirm-button label for a pending close.
pub(crate) fn close_prompt(reason: &CloseReason, label: &str) -> labonair_ui_kit::ConfirmPrompt {
    use labonair_ui_kit::ConfirmPrompt;
    match reason {
        CloseReason::DirtyEditor => ConfirmPrompt::destructive(
            format!("Discard changes to \u{201c}{label}\u{201d}?"),
            "Your unsaved changes will be lost.",
            "Discard",
        ),
        CloseReason::RunningJob => ConfirmPrompt::destructive(
            format!("End the process in \u{201c}{label}\u{201d}?"),
            "The running process is terminated and the session ends.",
            "End process",
        ),
        CloseReason::CloseSpace(name, n) => ConfirmPrompt::destructive(
            format!("Close Space \u{201c}{name}\u{201d}?"),
            format!(
                "It is deleted when nobody else is in it; unsaved changes in {n} {} are discarded.",
                if *n == 1 { "tab" } else { "tabs" }
            ),
            "Close Space",
        ),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HostRestore {
    /// The session is alive in the daemon: attach it (no resume banner, the
    /// process is still running).
    Attach(u64),
    /// Fall back to scrollback replay in a fresh session.
    Replay,
}

/// Decide how a pane restores. `alive` is the daemon's session list.
///
/// A session counts when it carries the pane's tag (its scrollback uuid, unique
/// per pane); the stored id is only a tie-breaker, because ids restart with
/// every daemon lifetime and the snapshot may be older than the session (the
/// app was killed before it saved). Replaying while a session with the tag is
/// alive would leave that session running unseen.
pub(crate) fn decide(
    host_session_id: Option<u64>,
    scrollback_id: Option<&str>,
    alive: &[BackgroundSession],
) -> HostRestore {
    let Some(tag) = scrollback_id else {
        return HostRestore::Replay;
    };
    alive
        .iter()
        .filter(|s| s.pane_tag.as_deref() == Some(tag))
        .max_by_key(|s| (Some(s.id) == host_session_id, !s.attached, s.id))
        .map_or(HostRestore::Replay, |s| HostRestore::Attach(s.id))
}

/// What startup does with the host's sessions that no open pane holds.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct SweepPlan {
    /// Exited sessions: acknowledge (remove from the host).
    pub ack: Vec<u64>,
    /// Live sessions nothing holds: end them.
    pub end: Vec<u64>,
}

/// `adopted`: host ids of the panes this app holds. `space_tags`: pane tags
/// persisted Spaces still reference (their sessions belong to a Space), `None`
/// when that lookup failed, in which case no live session is ended. A
/// session another client is attached to is theirs.
pub(crate) fn sweep_plan(
    alive: &[BackgroundSession],
    adopted: &[u64],
    space_tags: Option<&HashSet<String>>,
) -> SweepPlan {
    let mut plan = SweepPlan::default();
    for s in alive
        .iter()
        .filter(|s| !s.attached && !adopted.contains(&s.id))
    {
        if s.exited {
            plan.ack.push(s.id);
        } else if space_tags
            .is_some_and(|tags| !s.pane_tag.as_ref().is_some_and(|t| tags.contains(t)))
        {
            plan.end.push(s.id);
        }
    }
    plan
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A live, hosted, unreferenced, idle session.
    const BASE: CloseFacts = CloseFacts {
        exited: false,
        referenced_by_other_space: false,
        foreground_running: false,
    };

    fn with(f: impl FnOnce(&mut CloseFacts)) -> CloseAction {
        let mut facts = BASE;
        f(&mut facts);
        close_action(&facts)
    }

    #[test]
    fn close_table() {
        use CloseAction::*;
        assert_eq!(with(|_| {}), EndSession);
        assert_eq!(
            with(|f| f.foreground_running = true),
            EndSessionAfterConfirm
        );
        assert_eq!(with(|f| f.referenced_by_other_space = true), KeepReferenced);
        assert_eq!(
            with(|f| {
                f.referenced_by_other_space = true;
                f.foreground_running = true;
            }),
            KeepReferenced
        );
        assert_eq!(with(|f| f.exited = true), EndSession);
        assert_eq!(
            with(|f| {
                f.exited = true;
                f.referenced_by_other_space = true;
            }),
            EndSession
        );
    }

    fn session(id: u64, tag: Option<&str>, exited: bool, attached: bool) -> BackgroundSession {
        BackgroundSession {
            id,
            pane_tag: tag.map(str::to_string),
            persist_key: format!("persist-{id}"),
            label: None,
            cwd: None,
            title: None,
            exited,
            attached,
            attached_count: u32::from(attached),
            foreground: None,
            restored: false,
        }
    }

    fn alive() -> Vec<BackgroundSession> {
        vec![
            session(1, Some("lost"), false, false),
            session(2, Some("done"), true, false),
            session(3, Some("open-pane"), false, false), // adopted below
            session(4, Some("other-window"), false, true),
            session(5, Some("in-space"), false, false),
            session(6, None, false, false),
            session(7, Some("done-too"), true, true), // exited but held elsewhere
        ]
    }

    #[test]
    fn sweep_ends_live_unheld_sessions_and_acks_exited_ones() {
        let spaces: HashSet<String> = ["in-space".to_string()].into_iter().collect();
        let p = sweep_plan(&alive(), &[3], Some(&spaces));
        assert_eq!(p.end, [1, 6]);
        assert_eq!(p.ack, [2]);
    }

    #[test]
    fn failed_space_lookup_ends_no_session() {
        let p = sweep_plan(&alive(), &[3], None);
        assert!(p.end.is_empty());
        assert_eq!(p.ack, [2]);
    }

    #[test]
    fn nothing_to_sweep_without_sessions() {
        assert_eq!(
            sweep_plan(&[], &[], Some(&HashSet::new())),
            SweepPlan::default()
        );
    }

    fn live(id: u64, tag: Option<&str>, attached: bool) -> BackgroundSession {
        BackgroundSession {
            id,
            pane_tag: tag.map(str::to_string),
            persist_key: format!("persist-{id}"),
            label: None,
            cwd: None,
            title: None,
            exited: false,
            attached,
            attached_count: u32::from(attached),
            foreground: None,
            restored: false,
        }
    }

    #[test]
    fn attaches_the_live_session_carrying_the_panes_tag() {
        let alive = [live(4, Some("sb-a"), false)];
        assert_eq!(
            decide(Some(4), Some("sb-a"), &alive),
            HostRestore::Attach(4)
        );
        // A stale snapshot (id gone or missing) still finds the session by tag.
        assert_eq!(
            decide(Some(5), Some("sb-a"), &alive),
            HostRestore::Attach(4)
        );
        assert_eq!(decide(None, Some("sb-a"), &alive), HostRestore::Attach(4));
        // Another pane's tag, no tag, or an empty daemon: replay.
        assert_eq!(decide(Some(4), Some("sb-b"), &alive), HostRestore::Replay);
        assert_eq!(decide(Some(4), None, &alive), HostRestore::Replay);
        assert_eq!(decide(Some(4), Some("sb-a"), &[]), HostRestore::Replay);
    }

    #[test]
    fn one_session_list_serves_every_hosted_pane_of_a_restore() {
        // The restore fetches the host's list once; each pane decides from it.
        let alive: Vec<_> = (0..5)
            .map(|i| live(10 + i, Some(&format!("sb-{i}")), false))
            .collect();
        for i in 0..5 {
            assert_eq!(
                decide(None, Some(&format!("sb-{i}")), &alive),
                HostRestore::Attach(10 + i)
            );
        }
        assert_eq!(decide(None, Some("sb-gone"), &alive), HostRestore::Replay);
    }

    #[test]
    fn twins_prefer_the_stored_id_then_a_free_then_the_newest_live() {
        let alive = [
            live(3, Some("sb-a"), false),
            live(6, Some("sb-a"), true),
            live(7, Some("sb-a"), false),
        ];
        assert_eq!(
            decide(Some(3), Some("sb-a"), &alive),
            HostRestore::Attach(3)
        );
        assert_eq!(decide(None, Some("sb-a"), &alive), HostRestore::Attach(7));
    }

    #[test]
    fn space_close_and_quit_tables() {
        assert_eq!(
            SpaceCloseAction::from_deleted(false),
            SpaceCloseAction::LeaveOnly
        );
        assert_eq!(
            SpaceCloseAction::from_deleted(true),
            SpaceCloseAction::LeaveAndDelete
        );
        assert_eq!(quit_action(QuitMode::Normal), QuitAction::Disconnect);
        assert_eq!(quit_action(QuitMode::StopAllSessions), QuitAction::StopAll);
    }
}

#[cfg(test)]
mod prompt_tests {
    use super::*;

    #[test]
    fn quit_prompt_table() {
        assert!(quit_needs_confirmation(true, true, true));
        assert!(!quit_needs_confirmation(true, true, false), "setting off");
        assert!(
            !quit_needs_confirmation(true, false, true),
            "no live session"
        );
        assert!(
            !quit_needs_confirmation(false, true, true),
            "detached server"
        );
    }

    #[test]
    fn close_copy_depends_on_reason() {
        let p = close_prompt(&CloseReason::DirtyEditor, "a.rs");
        assert_eq!(p.title.as_ref(), "Discard changes to \u{201c}a.rs\u{201d}?");
        assert_eq!(p.confirm_label.as_ref(), "Discard");
        let p = close_prompt(&CloseReason::RunningJob, "zsh");
        assert!(
            p.title.contains("process in \u{201c}zsh\u{201d}") && p.message.contains("terminated")
        );
        let p = close_prompt(&CloseReason::CloseSpace("S".into(), 1), "x");
        assert!(p.title.contains("Space \u{201c}S\u{201d}") && p.message.contains("1 tab are"));
        assert_eq!(p.confirm_label.as_ref(), "Close Space");
        let p = close_prompt(&CloseReason::CloseSpace("S".into(), 3), "x");
        assert!(p.message.contains("3 tabs are"));
    }
}
