// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The single home of hosted-session lifecycle rules (ADR 0026, 0027, 0009).
//! Pure: the facts come from the caller, nothing here does I/O.
//!
//! | Event | Condition | Decision |
//! |---|---|---|
//! | Close tab/pane | explicit `Detach` (any state, no confirmation) | [`CloseAction::Detach`] |
//! | | not hosted, or another view attached | [`CloseAction::Detach`] |
//! | | exited, last view | [`CloseAction::EndSession`] (acknowledge) |
//! | | live, referenced by another Space/tab | [`CloseAction::Detach`] |
//! | | live, foreground job | [`CloseAction::EndSessionAfterConfirm`] |
//! | | live, nothing else holds it | [`CloseAction::EndSession`] |
//! | Close Space | another live lease remains | [`SpaceCloseAction::LeaveOnly`] (tabs detach) |
//! | | no live lease remains | [`SpaceCloseAction::LeaveAndDelete`] (tabs close as above) |
//! | Quit, crash, window close | | detach ([`QuitAction::DetachAll`]) |
//! | `Quit and Stop All Sessions` | | [`QuitAction::StopAll`] |
//! | Quit prompt (`confirmQuitWithActiveSessions`) | setting off, or no running app-bound shell | [`QuitPrompt`] `None` (closes at once) |
//! | | detached mode and the window holds hosted sessions | [`QuitPrompt::KeepOrStop`] (Quit / Quit and stop all / Cancel) |
//! | | otherwise | [`QuitPrompt::Anyway`] (Quit anyway / Cancel) |
//! | Restore a hosted pane | live session carries the pane tag | [`HostRestore::Attach`] |
//! | | no such session | [`HostRestore::Replay`] |
//! | Startup, unheld host session | exited | [`OrphanPlan::ack`] |
//! | | live, owned by a persisted Space | left alone |
//! | | live, otherwise | by `terminal.orphanSessions`: offer / open / ignore |
//!
//! Restore order per pane: attach if the session is alive in the daemon, else
//! replay persisted scrollback into a fresh shell. Sessions no pane claims are
//! offered, never silently leaked.

use std::collections::HashSet;

use labonair_settings::content::terminal::{OrphanSessions, SessionHostMode};
use labonair_terminal::BackgroundSession;

/// What is known about a hosted session when one of its views closes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CloseFacts {
    /// The pane's session lives in the detached host.
    pub hosted: bool,
    /// The shell already exited (the pane shows its exit state).
    pub exited: bool,
    /// Views attached to the session, this one included (`0` = not reported
    /// yet, counted as just this view).
    pub attached_count: u32,
    /// A persisted tab of another Space (or another tab) holds the session.
    pub referenced_by_other_space: bool,
    /// A job other than the shell is running in it.
    pub foreground_running: bool,
    /// The user asked to `Detach`: keep the session, whatever else is true.
    pub explicit_detach: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CloseAction {
    /// Close the view only; the session keeps running in the host.
    Detach,
    /// End the session in the host (an exited one is acknowledged).
    EndSession,
    /// As [`Self::EndSession`], but a foreground job dies with it: ask first.
    EndSessionAfterConfirm,
}

pub(crate) fn close_action(f: &CloseFacts) -> CloseAction {
    if f.explicit_detach || !f.hosted || f.attached_count > 1 {
        return CloseAction::Detach;
    }
    // Nothing left to resume: the last view leaving acknowledges it, whatever
    // a Space still remembers (restore falls back to scrollback replay).
    if f.exited {
        return CloseAction::EndSession;
    }
    if f.referenced_by_other_space {
        return CloseAction::Detach;
    }
    if f.foreground_running {
        CloseAction::EndSessionAfterConfirm
    } else {
        CloseAction::EndSession
    }
}

/// Close Space (ADR 0027): the window always leaves; the Space is deleted
/// only when no other participant holds a live lease. Mirrors
/// `WorkspaceStorage::leave_and_delete_if_empty`, which decides atomically.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SpaceCloseAction {
    /// The Space survives for others; this window's tabs only detach.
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

pub(crate) fn space_close_action(other_live_lease: bool) -> SpaceCloseAction {
    if other_live_lease {
        SpaceCloseAction::LeaveOnly
    } else {
        SpaceCloseAction::LeaveAndDelete
    }
}

/// How the app ends (ADR 0026).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum QuitMode {
    /// Quit, crash or window close. Those paths (shell `on_window_should_close`)
    /// only detach by construction and never call the host; the variant
    /// documents the table row and is exercised by the test.
    #[cfg_attr(not(test), allow(dead_code))]
    Normal,
    /// `Terminal: Quit and Stop All Sessions`.
    StopAllSessions,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum QuitAction {
    /// Sessions keep running in the host (exited ones are acknowledged).
    DetachAll,
    /// The host stops with all its sessions.
    StopAll,
}

pub(crate) fn quit_action(mode: QuitMode) -> QuitAction {
    match mode {
        QuitMode::Normal => QuitAction::DetachAll,
        QuitMode::StopAllSessions => QuitAction::StopAll,
    }
}

/// Which confirmation the window-close/quit hook shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuitPrompt {
    /// Detached mode with hosted sessions: keep them, stop them, or cancel.
    KeepOrStop,
    /// App-bound shells only: they end with the app.
    Anyway,
}

/// `has_running_shells` keeps its meaning (a live app-bound shell; hosted ones
/// never count, ADR 0009), so hosted-only windows still close without asking.
pub fn quit_prompt_kind(
    mode: SessionHostMode,
    has_hosted: bool,
    has_running_shells: bool,
    setting: bool,
) -> Option<QuitPrompt> {
    if !setting || !has_running_shells {
        return None;
    }
    Some(if mode == SessionHostMode::Detached && has_hosted {
        QuitPrompt::KeepOrStop
    } else {
        QuitPrompt::Anyway
    })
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
pub(crate) fn close_prompt_text(reason: &CloseReason, label: &str) -> (String, &'static str) {
    match reason {
        CloseReason::DirtyEditor => (
            format!("Discard unsaved changes to \u{201c}{label}\u{201d}?"),
            "Discard",
        ),
        CloseReason::RunningJob => (
            format!(
                "End the running process in \u{201c}{label}\u{201d}? The session will be terminated."
            ),
            "End process",
        ),
        CloseReason::CloseSpace(name, n) => (
            format!(
                "Close Space \u{201c}{name}\u{201d}? It is deleted when nobody else is in it; \
                 unsaved changes in {n} {} are discarded.",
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

/// Sessions to offer as "recovered": nobody holds them (`attached` would mean
/// another window or instance does) and this app has not adopted them. A
/// session whose tag an open pane carries still counts: restore adopts at most
/// one session per tag, any twin is a leftover.
fn orphans<'a>(alive: &'a [BackgroundSession], adopted_ids: &[u64]) -> Vec<&'a BackgroundSession> {
    alive
        .iter()
        .filter(|s| !s.attached && !adopted_ids.contains(&s.id))
        .collect()
}

/// What startup does with the host's sessions that no open pane holds.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct OrphanPlan {
    /// Exited orphans: acknowledge (remove from the host).
    pub ack: Vec<u64>,
    /// Live orphans to offer in one notification.
    pub offer: Vec<BackgroundSession>,
    /// Live orphans to open as tabs right away.
    pub open: Vec<BackgroundSession>,
}

/// `adopted`: host ids of the panes this app holds. `space_tags`: pane tags
/// persisted Spaces still reference (their sessions belong to a Space, not to
/// nobody).
pub(crate) fn orphan_plan(
    alive: &[BackgroundSession],
    adopted: &[u64],
    space_tags: &HashSet<String>,
    mode: OrphanSessions,
) -> OrphanPlan {
    let mut plan = OrphanPlan::default();
    for s in orphans(alive, adopted) {
        let owned = s.pane_tag.as_ref().is_some_and(|t| space_tags.contains(t));
        if s.exited {
            plan.ack.push(s.id);
        } else if owned {
            continue;
        } else {
            match mode {
                OrphanSessions::Ask => plan.offer.push(s.clone()),
                OrphanSessions::Open => plan.open.push(s.clone()),
                OrphanSessions::Ignore => {}
            }
        }
    }
    plan
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A live, hosted, sole-view, unreferenced, idle session.
    const BASE: CloseFacts = CloseFacts {
        hosted: true,
        exited: false,
        attached_count: 1,
        referenced_by_other_space: false,
        foreground_running: false,
        explicit_detach: false,
    };

    fn with(f: impl FnOnce(&mut CloseFacts)) -> CloseAction {
        let mut facts = BASE;
        f(&mut facts);
        close_action(&facts)
    }

    #[test]
    fn close_table() {
        use CloseAction::*;
        // Sole view, nothing else references it.
        assert_eq!(with(|_| {}), EndSession);
        assert_eq!(with(|f| f.attached_count = 0), EndSession);
        assert_eq!(
            with(|f| f.foreground_running = true),
            EndSessionAfterConfirm
        );
        // Explicit Detach wins over every other fact, without a prompt.
        assert_eq!(with(|f| f.explicit_detach = true), Detach);
        assert_eq!(
            with(|f| {
                f.explicit_detach = true;
                f.foreground_running = true;
            }),
            Detach
        );
        assert_eq!(
            with(|f| {
                f.explicit_detach = true;
                f.exited = true;
            }),
            Detach
        );
        // Not hosted: the host has nothing to do.
        assert_eq!(with(|f| f.hosted = false), Detach);
        // Another window/instance is attached.
        assert_eq!(with(|f| f.attached_count = 2), Detach);
        assert_eq!(
            with(|f| {
                f.attached_count = 2;
                f.foreground_running = true;
            }),
            Detach
        );
        // Another Space/tab references it.
        assert_eq!(with(|f| f.referenced_by_other_space = true), Detach);
        assert_eq!(
            with(|f| {
                f.referenced_by_other_space = true;
                f.foreground_running = true;
            }),
            Detach
        );
        // Exited: acknowledged by the last view, even if a Space remembers it.
        assert_eq!(with(|f| f.exited = true), EndSession);
        assert_eq!(
            with(|f| {
                f.exited = true;
                f.referenced_by_other_space = true;
            }),
            EndSession
        );
        // ... but never from under another attached view.
        assert_eq!(
            with(|f| {
                f.exited = true;
                f.attached_count = 2;
            }),
            Detach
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
        }
    }

    fn ids(sessions: &[BackgroundSession]) -> Vec<u64> {
        sessions.iter().map(|s| s.id).collect()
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

    fn plan(mode: OrphanSessions) -> OrphanPlan {
        let spaces: HashSet<String> = ["in-space".to_string()].into_iter().collect();
        orphan_plan(&alive(), &[3], &spaces, mode)
    }

    #[test]
    fn ask_offers_live_orphans_and_acks_exited_ones() {
        let p = plan(OrphanSessions::Ask);
        assert_eq!(ids(&p.offer), [1, 6]);
        assert_eq!(p.ack, [2]);
        assert!(p.open.is_empty());
    }

    #[test]
    fn open_opens_live_orphans_and_acks_exited_ones() {
        let p = plan(OrphanSessions::Open);
        assert_eq!(ids(&p.open), [1, 6]);
        assert_eq!(p.ack, [2]);
        assert!(p.offer.is_empty());
    }

    #[test]
    fn ignore_only_acks_exited_ones() {
        let p = plan(OrphanSessions::Ignore);
        assert!(p.open.is_empty() && p.offer.is_empty());
        assert_eq!(p.ack, [2]);
    }

    #[test]
    fn nothing_to_do_without_orphans() {
        let p = orphan_plan(&[], &[], &HashSet::new(), OrphanSessions::Ask);
        assert_eq!(p, OrphanPlan::default());
    }

    // Restore decision and orphan filter (formerly `host_restore`).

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
    fn orphans_skip_adopted_and_foreign_sessions_but_keep_twins() {
        let alive = [
            live(1, Some("open-pane"), false),
            live(2, Some("lost-pane"), false),
            live(3, None, false),
            live(4, Some("other-window"), true),
            live(5, Some("open-pane"), false),
        ];
        // 5 was adopted by the pane tagged "open-pane": its twin 1 is a leftover.
        let found = orphans(&alive, &[5]);
        let ids: Vec<u64> = found.iter().map(|s| s.id).collect();
        assert_eq!(ids, vec![1, 2, 3]);
    }

    #[test]
    fn space_close_and_quit_tables() {
        assert_eq!(space_close_action(true), SpaceCloseAction::LeaveOnly);
        assert_eq!(space_close_action(false), SpaceCloseAction::LeaveAndDelete);
        assert_eq!(quit_action(QuitMode::Normal), QuitAction::DetachAll);
        assert_eq!(quit_action(QuitMode::StopAllSessions), QuitAction::StopAll);
    }
}

#[cfg(test)]
mod prompt_tests {
    use super::*;
    use SessionHostMode::{App, Detached};

    #[test]
    fn quit_prompt_table() {
        assert_eq!(quit_prompt_kind(Detached, true, true, false), None);
        assert_eq!(quit_prompt_kind(Detached, true, false, true), None);
        assert_eq!(
            quit_prompt_kind(Detached, true, true, true),
            Some(QuitPrompt::KeepOrStop)
        );
        assert_eq!(
            quit_prompt_kind(Detached, false, true, true),
            Some(QuitPrompt::Anyway)
        );
        assert_eq!(
            quit_prompt_kind(App, true, true, true),
            Some(QuitPrompt::Anyway)
        );
    }

    #[test]
    fn close_copy_depends_on_reason() {
        let (m, b) = close_prompt_text(&CloseReason::DirtyEditor, "a.rs");
        assert_eq!(
            (m.as_str(), b),
            (
                "Discard unsaved changes to \u{201c}a.rs\u{201d}?",
                "Discard"
            )
        );
        let (m, _) = close_prompt_text(&CloseReason::RunningJob, "zsh");
        assert!(
            m.contains("End the running process in \u{201c}zsh\u{201d}")
                && m.contains("terminated")
        );
        let (m, b) = close_prompt_text(&CloseReason::CloseSpace("S".into(), 1), "x");
        assert!(
            m.contains("Space \u{201c}S\u{201d}") && m.contains("1 tab are") && b == "Close Space"
        );
        let (m, _) = close_prompt_text(&CloseReason::CloseSpace("S".into(), 3), "x");
        assert!(m.contains("3 tabs are"));
    }
}
