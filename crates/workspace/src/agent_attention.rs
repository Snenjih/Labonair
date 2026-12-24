// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The `AgentAttention` controller: what keeps the user's attention on running
//! agents, namely the keep-awake assertion with its cooldown, the Dock badge
//! and the pane each agent notification points at.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui::Task;

use crate::pane::PaneId;

pub(crate) struct AgentAttention {
    keep_awake: labonair_power::KeepAwakeController,
    keep_awake_until: Option<Instant>,
    dock_badge: labonair_notifications::DockBadge,
    notification_targets: HashMap<u64, PaneId>,
    _sync: Task<()>,
}

impl AgentAttention {
    pub(crate) fn new(sync: Task<()>) -> Self {
        Self {
            keep_awake: labonair_power::KeepAwakeController::new(),
            keep_awake_until: None,
            dock_badge: labonair_notifications::DockBadge::new(),
            notification_targets: HashMap::new(),
            _sync: sync,
        }
    }

    pub(crate) fn set_badge(&mut self, count: usize) {
        self.dock_badge.set(count);
    }

    /// Holds the assertion while an agent works and releases it `cooldown`
    /// after the last one finished; `None` means the setting is off.
    pub(crate) fn sync_keep_awake(&mut self, cooldown: Option<Duration>, agent_working: bool) {
        let Some(cooldown) = cooldown else {
            self.keep_awake.set_active(false);
            self.keep_awake_until = None;
            return;
        };
        if agent_working {
            self.keep_awake_until = None;
            self.keep_awake.set_active(true);
            return;
        }
        if !self.keep_awake.is_active() {
            self.keep_awake_until = None;
            return;
        }
        let now = Instant::now();
        let deadline = *self.keep_awake_until.get_or_insert_with(|| now + cooldown);
        if now >= deadline {
            self.keep_awake.set_active(false);
            self.keep_awake_until = None;
        }
    }

    pub(crate) fn retain_notifications(&mut self, live: impl Fn(u64) -> bool) {
        self.notification_targets.retain(|id, _| live(*id));
    }

    pub(crate) fn remember_target(&mut self, notification_id: u64, pane: PaneId) {
        self.notification_targets.insert(notification_id, pane);
    }

    pub(crate) fn take_target(&mut self, notification_id: u64) -> Option<PaneId> {
        self.notification_targets.remove(&notification_id)
    }

    pub(crate) fn forget_pane(&mut self, pane: PaneId) {
        self.notification_targets.retain(|_, p| *p != pane);
    }
}
