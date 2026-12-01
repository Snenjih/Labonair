// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Close and startup-orphan decisions for hosted terminal sessions
//! (ADR 0026). Pure: the facts come from the caller, nothing here does I/O.
//!
//! Closing a hosted terminal tab/pane ends its host session when nothing else
//! holds it; quit, crash and window close only detach (they never reach this
//! module).

use std::collections::HashSet;

use labonair_settings::content::terminal::OrphanSessions;
use labonair_terminal::BackgroundSession;

use crate::host_restore;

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
    if !f.hosted || f.attached_count > 1 {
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
    for s in host_restore::orphans(alive, adopted) {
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
}
