// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Notifications confirmation adapter for the CLI-owned agent skill setup.

use std::time::Duration;

use gpui::App;
use labonair_cli::agent_skill::{SkillStatus, TargetStatus};
use labonair_notifications::{notification_center, Notification, NotificationActionEvent};

const INSTALL_ACTION: &str = "cli.install-agent-skill";

pub(crate) fn request_setup(targets: Vec<TargetStatus>, cx: &mut App) {
    let rows = targets
        .iter()
        .map(|target| {
            format!(
                "{} — {}",
                target.path.join("SKILL.md").display(),
                target.status.as_str()
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let details = serde_json::to_string(&targets).unwrap_or_default();
    let has_foreign = targets
        .iter()
        .any(|target| matches!(target.status, SkillStatus::Foreign | SkillStatus::Outdated));
    let guidance = if has_foreign {
        "\nExisting foreign or modified skills are preserved. Use `labonair skill setup --force` to replace one."
    } else {
        ""
    };
    notification_center(cx).update(cx, |center, cx| {
        let notification = Notification::info(
            "Install Labonair for Agents?",
            format!("Review these skill files:\n{rows}{guidance}"),
        )
        .source("Labonair CLI")
        .details(details)
        .toast_for(Duration::from_secs(30));
        center.push(
            if targets
                .iter()
                .any(|target| target.status == SkillStatus::Missing)
            {
                notification.action(INSTALL_ACTION, "Install")
            } else {
                notification
            },
            cx,
        );
    });
}

pub(crate) fn notify_error(message: String, cx: &mut App) {
    notification_center(cx).update(cx, |center, cx| {
        center.push(
            Notification::problem(&crate::problems::COULD_NOT_PREPARE_AGENT_SKILL, message)
                .source("Labonair CLI"),
            cx,
        );
    });
}

pub(crate) fn init(cx: &mut App) {
    let center = notification_center(cx);
    let action_center = center.clone();
    cx.subscribe(&center, move |_, event: &NotificationActionEvent, cx| {
        if event.action_id != INSTALL_ACTION {
            return;
        }
        let targets = action_center
            .read(cx)
            .snapshots()
            .into_iter()
            .find(|snapshot| snapshot.id == event.notification_id)
            .and_then(|snapshot| snapshot.details)
            .and_then(|details| serde_json::from_str::<Vec<TargetStatus>>(&details).ok());
        let Some(targets) = targets else {
            notify_error("The install request is no longer available".into(), cx);
            return;
        };
        cx.spawn(async move |cx| {
            let result = cx
                .background_executor()
                .spawn(async move { labonair_cli::agent_skill::setup(&targets, false, false) })
                .await;
            let _ = cx.update(|cx| {
                let summary = result
                    .iter()
                    .map(|target| format!("{}: {}", target.agent.as_str(), target.status.as_str()))
                    .collect::<Vec<_>>()
                    .join(", ");
                notification_center(cx).update(cx, |center, cx| {
                    center.push(
                        Notification::info("Agent skill setup finished", summary)
                            .source("Labonair CLI"),
                        cx,
                    );
                });
            });
        })
        .detach();
    })
    .detach();
}
