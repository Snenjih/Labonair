// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Notifications requested by terminal programs (OSC 9 / OSC 777),
//! and the publication of notifications that point back at a pane.

use std::{collections::HashSet, time::Duration};

use gpui::Context;
use labonair_notifications::{Notification, SystemNotificationTarget};
use labonair_settings::Settings as _;
use labonair_terminal::TerminalNotification;

use crate::agent_integration::encode_pane_target;
use crate::pane::PaneId;
use crate::Workspace;

pub(crate) const SHOW_PANE_ACTION: &str = "terminal.show-pane";

/// Title and body shown for a program notification. The prefix keeps program
/// text from passing as a message of Labonair itself.
fn presentation(notification: &TerminalNotification) -> (String, String) {
    let title = match &notification.title {
        Some(title) => format!("Terminal: {title}"),
        None => "Terminal notification".to_string(),
    };
    (title, notification.body.clone())
}

impl Workspace {
    pub(crate) fn publish_program_notification(
        &mut self,
        pane_id: PaneId,
        notification: &TerminalNotification,
        cx: &mut Context<Self>,
    ) {
        // Read per event, so the switch applies live.
        let enabled = labonair_settings::WorkspaceSettings::try_get(cx)
            .is_none_or(|settings| settings.terminal_program_notifications());
        if !enabled {
            return;
        }
        let (title, body) = presentation(notification);
        let key = format!("terminal:program:{pane_id:?}:{title}:{body}");
        let notification = Notification::info(title, body)
            .source("terminal")
            .dedupe_key(key)
            .action(SHOW_PANE_ACTION, "Show terminal")
            .toast_for(Duration::from_secs(8));
        let notification =
            if let Some(target) = SystemNotificationTarget::new(encode_pane_target(pane_id)) {
                notification.system_target(target)
            } else {
                notification
            };
        self.publish_pane_notification(pane_id, notification, cx);
    }

    /// Push a notification whose action focuses `pane_id`.
    pub(crate) fn publish_pane_notification(
        &mut self,
        pane_id: PaneId,
        notification: Notification,
        cx: &mut Context<Self>,
    ) {
        let center = labonair_notifications::notification_center(cx);
        let notification_id = center.update(cx, |center, cx| center.push(notification, cx));
        let retained: HashSet<_> = center
            .read(cx)
            .snapshots()
            .into_iter()
            .map(|notification| notification.id)
            .collect();
        self.agent_notification_targets
            .retain(|id, _| retained.contains(id));
        if let Some(notification_id) = notification_id {
            self.agent_notification_targets
                .insert(notification_id, pane_id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn program_text_is_marked_as_coming_from_a_terminal() {
        let titled = TerminalNotification::new(Some("Update available"), "run me").unwrap();
        assert_eq!(presentation(&titled).0, "Terminal: Update available");
        let plain = TerminalNotification::new(None, "done").unwrap();
        assert_eq!(
            presentation(&plain),
            ("Terminal notification".to_string(), "done".to_string())
        );
    }
}
