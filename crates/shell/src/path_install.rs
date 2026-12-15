// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Shell confirmation adapter for the CLI-owned PATH-link operation.

use std::time::Duration;

use gpui::App;
use labonair_cli::path_install::{PathInstallError, PathInstallPlan};
use labonair_notifications::{notification_center, Notification, NotificationActionEvent};

const INSTALL_ACTION: &str = "cli.install-path-link";

pub(crate) fn request_install(plan: PathInstallPlan, cx: &mut App) {
    let details = serde_json::to_string(&plan).unwrap_or_default();
    notification_center(cx).update(cx, |center, cx| {
        center.push(
            Notification::info(
                "Install Labonair in PATH?",
                format!(
                    "Link {} to {}",
                    plan.link.display(),
                    plan.executable.display()
                ),
            )
            .source("Labonair CLI")
            .details(details)
            .action(INSTALL_ACTION, "Install")
            .toast_for(Duration::from_secs(10)),
            cx,
        );
    });
}

pub(crate) fn notify_error(message: String, cx: &mut App) {
    notification_center(cx).update(cx, |center, cx| {
        center.push(
            Notification::problem(&crate::problems::COULD_NOT_PREPARE_PATH_INSTALL, message)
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
        let plan = action_center
            .read(cx)
            .snapshots()
            .into_iter()
            .find(|snapshot| snapshot.id == event.notification_id)
            .and_then(|snapshot| snapshot.details)
            .and_then(|details| serde_json::from_str::<PathInstallPlan>(&details).ok());
        let Some(plan) = plan else {
            notify_error("The install request is no longer available".into(), cx);
            return;
        };
        cx.spawn(async move |cx| {
            let result = cx
                .background_executor()
                .spawn(async move { labonair_cli::path_install::install(&plan) })
                .await;
            let _ = cx.update(|cx| match result {
                Ok(()) => notification_center(cx).update(cx, |center, cx| {
                    center.push(
                        Notification::success(
                            "Labonair is available in PATH",
                            "The symbolic link was created.",
                        )
                        .source("Labonair CLI"),
                        cx,
                    );
                }),
                Err(PathInstallError::AlreadyInstalled(path)) => {
                    notification_center(cx).update(cx, |center, cx| {
                        center.push(
                            Notification::info(
                                "Labonair is already in PATH",
                                path.display().to_string(),
                            )
                            .source("Labonair CLI"),
                            cx,
                        );
                    })
                }
                Err(error) => notify_error(error.to_string(), cx),
            });
        })
        .detach();
    })
    .detach();
}
