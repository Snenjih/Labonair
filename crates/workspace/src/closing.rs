// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The `Closing` controller: closes waiting for the close dialog's answer,
//! the open quit confirmation and the recently closed tabs for reopening.

use std::collections::VecDeque;

use labonair_commands::DecisionSender;
use labonair_commands_core::Decision;

use crate::close_commands::CloseTarget;
use crate::pane_kind::PaneKind;
use crate::tabs::TabData;
use crate::QuitKind;

const CLOSED_TABS_KEPT: usize = 20;

/// A close waiting for the close dialog's answer.
pub(crate) struct PendingClose {
    pub(crate) target: CloseTarget,
    reply: DecisionSender,
}

impl PendingClose {
    pub(crate) fn answer(self, decision: Decision) {
        self.reply.send(decision);
    }
}

/// A tab closed in this window, kept so it can be reopened.
#[derive(Clone)]
pub(crate) struct ClosedTab {
    pub(crate) kind: PaneKind,
    pub(crate) data: TabData,
    pub(crate) custom_title: Option<String>,
    pub(crate) pinned: bool,
}

#[derive(Default)]
pub(crate) struct Closing {
    closed_tabs: VecDeque<ClosedTab>,
    /// The front close owns the open close dialog; the others follow in order.
    pending: VecDeque<PendingClose>,
    quit: Option<QuitKind>,
}

impl Closing {
    pub(crate) fn remember_closed(&mut self, tab: ClosedTab) {
        self.closed_tabs.push_back(tab);
        while self.closed_tabs.len() > CLOSED_TABS_KEPT {
            self.closed_tabs.pop_front();
        }
    }

    pub(crate) fn last_closed(&self) -> Option<&ClosedTab> {
        self.closed_tabs.back()
    }

    pub(crate) fn forget_last_closed(&mut self) {
        self.closed_tabs.pop_back();
    }

    pub(crate) fn queue(&mut self, target: CloseTarget, reply: DecisionSender) {
        self.pending.push_back(PendingClose { target, reply });
    }

    pub(crate) fn prompt(&self) -> Option<CloseTarget> {
        self.pending.front().map(|entry| entry.target)
    }

    pub(crate) fn queued(&self) -> usize {
        self.pending.len()
    }

    pub(crate) fn is_waiting(&self, target: CloseTarget) -> bool {
        self.pending.iter().any(|entry| entry.target == target)
    }

    pub(crate) fn pop_front(&mut self) -> Option<PendingClose> {
        self.pending.pop_front()
    }

    /// Confirms and removes every queued close of `target`; whether any waited.
    pub(crate) fn resolve(&mut self, target: CloseTarget) -> bool {
        let mut forgot = false;
        let mut kept = VecDeque::new();
        for entry in self.pending.drain(..) {
            if entry.target == target {
                entry.answer(Decision::Confirmed);
                forgot = true;
            } else {
                kept.push_back(entry);
            }
        }
        self.pending = kept;
        forgot
    }

    pub(crate) fn cancel_all(&mut self) {
        for entry in self.pending.drain(..) {
            entry.answer(Decision::Cancelled);
        }
    }

    #[cfg(test)]
    pub(crate) fn drop_all(&mut self) {
        self.pending.clear();
    }

    pub(crate) fn ask_quit(&mut self, kind: QuitKind) {
        self.quit = Some(kind);
    }

    pub(crate) fn cancel_quit(&mut self) {
        self.quit = None;
    }

    pub(crate) fn take_quit(&mut self) -> Option<QuitKind> {
        self.quit.take()
    }

    pub(crate) fn quit_pending(&self) -> bool {
        self.quit.is_some()
    }

    pub(crate) fn is_asking(&self) -> bool {
        self.quit.is_some() || !self.pending.is_empty()
    }
}
