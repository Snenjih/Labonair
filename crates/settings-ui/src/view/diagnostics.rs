// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Publishing settings-file diagnostics to the notification center.

use super::*;

impl SettingsView {
    /// Publish settings-file diagnostics through the app-wide notification
    /// registry. Settings owns parsing and validation, but it must not render
    /// a second, settings-specific error surface: the statusbar notification
    /// dropdown is the single user-facing destination for these findings.
    pub(crate) fn publish_settings_diagnostics(&mut self, cx: &mut Context<Self>) {
        let (fingerprint, notifications) = {
            let Some(store) = cx.try_global::<SettingsStore>() else {
                return;
            };
            let mut fingerprint = String::new();
            let mut notifications = Vec::new();

            if let Some(error) = store.user_json_error() {
                let details = error.to_string();
                fingerprint.push_str("user-json:");
                fingerprint.push_str(&details);
                notifications.push(
                    Notification::problem(
                        &crate::problems::SETTINGS_FILE_SYNTAX_ERROR,
                        "config.json could not be parsed. Fix the file before editing settings.",
                    )
                    .source("settings")
                    .details(details),
                );
            }

            if let Some(error) = store.project_json_error() {
                let details = error.to_string();
                fingerprint.push_str("project-json:");
                fingerprint.push_str(&details);
                notifications.push(
                    Notification::problem(&crate::problems::PROJECT_SETTINGS_SYNTAX_ERROR,
                        "The project settings file could not be parsed. Fix it before editing project settings.",
                    )
                    .source("settings")
                    .details(details),
                );
            }

            for error in store.parse_errors() {
                let details = error.message.clone();
                fingerprint.push_str("parse:");
                fingerprint.push_str(error.area);
                fingerprint.push_str(&details);
                notifications.push(
                    Notification::problem(
                        &crate::problems::INVALID_SETTINGS_SECTION,
                        format!(
                            "The `{}` settings section is using its defaults.",
                            error.area
                        ),
                    )
                    .source("settings")
                    .details(details),
                );
            }

            for (layer, errors) in [
                ("user", store.schema_errors()),
                ("project", store.project_schema_errors()),
            ] {
                for error in errors {
                    let path = if error.json_path.is_empty() {
                        "the settings file"
                    } else {
                        error.json_path.as_str()
                    };
                    let details = error.to_string();
                    fingerprint.push_str(layer);
                    fingerprint.push_str(":schema:");
                    fingerprint.push_str(&details);
                    notifications.push(
                        Notification::problem(
                            &crate::problems::INVALID_SETTING,
                            format!("The {layer} setting `{path}` is using its default."),
                        )
                        .source("settings")
                        .details(details),
                    );
                }
            }

            for (layer, warnings) in [
                ("user", store.schema_warnings()),
                ("project", store.project_schema_warnings()),
            ] {
                for warning in warnings {
                    let path = if warning.json_path.is_empty() {
                        "the settings file"
                    } else {
                        warning.json_path.as_str()
                    };
                    let details = warning.to_string();
                    fingerprint.push_str(layer);
                    fingerprint.push_str(":warning:");
                    fingerprint.push_str(&details);
                    notifications.push(
                        Notification::problem(
                            &crate::problems::UNKNOWN_SETTINGS_KEY,
                            format!("The {layer} key `{path}` was ignored."),
                        )
                        .source("settings")
                        .details(details),
                    );
                }
            }

            for key in store.project_rejected_keys() {
                fingerprint.push_str("project-rejected:");
                fingerprint.push_str(key);
                notifications.push(
                    Notification::problem(
                        &crate::problems::PROJECT_SETTING_IGNORED,
                        format!("The project key `{key}` is not allowed."),
                    )
                    .source("settings")
                    .details("Project settings are limited to safe, non-network values."),
                );
            }

            (fingerprint, notifications)
        };

        if self.published_diagnostics.as_deref() == Some(fingerprint.as_str()) {
            return;
        }
        self.published_diagnostics = (!fingerprint.is_empty()).then_some(fingerprint);
        if notifications.is_empty() {
            return;
        }

        notification_center(cx).update(cx, |center, cx| {
            for notification in notifications {
                center.push(notification, cx);
            }
        });
    }
}
