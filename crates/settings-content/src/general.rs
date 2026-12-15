// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! `general` area — startup / lifecycle behaviour. Field names are camelCase on the
//! serde wire format.

use crate::MergeFrom;
use serde::{Deserialize, Serialize};

#[derive(
    Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum ControlSocketSetting {
    #[default]
    Off,
    On,
}

impl MergeFrom for ControlSocketSetting {
    fn merge_from(&mut self, other: &Self) {
        *self = *other;
    }
}

/// Whether the `labonair-host` server stops with the app (ADR 0007). It never
/// changes who holds the sessions; the server always does.
#[derive(
    Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "camelCase")]
pub enum ServerLifetime {
    /// The server exits when its last client closes.
    TiedToApp,
    /// The server keeps running until it is idle or stopped.
    #[default]
    Detached,
}

impl MergeFrom for ServerLifetime {
    fn merge_from(&mut self, other: &Self) {
        *self = *other;
    }
}

/// The app theme the user picked. `System` follows the OS appearance.
#[derive(
    Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum ThemePref {
    #[default]
    System,
    Light,
    Dark,
}

impl MergeFrom for ThemePref {
    fn merge_from(&mut self, other: &Self) {
        *self = *other;
    }
}

/// What the app opens on launch (when session restore has no snapshot).
#[derive(
    Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "kebab-case")]
pub enum StartupTab {
    /// Open one local terminal tab.
    Terminal,
    /// Open nothing — start on the empty-workspace surface.
    #[default]
    Empty,
}

impl MergeFrom for StartupTab {
    fn merge_from(&mut self, other: &Self) {
        *self = *other;
    }
}

#[derive(
    Clone, Debug, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema, MergeFrom,
)]
#[serde(default, rename_all = "camelCase")]
pub struct GeneralContent {
    pub theme: Option<ThemePref>,
    pub restore_window_state: Option<bool>,
    pub default_startup_tab: Option<StartupTab>,
    pub check_for_updates: Option<bool>,
    /// Reopen the previous tabs / split layout on the next launch.
    pub session_restore: Option<bool>,
    /// Enables the same-user local Unix control socket.
    pub control_socket: Option<ControlSocketSetting>,
    /// `detached` keeps the server running after the app quits; `tiedToApp`
    /// stops it with the last client.
    pub server_lifetime: Option<ServerLifetime>,
}

impl GeneralContent {
    pub fn defaults() -> Self {
        Self {
            theme: Some(ThemePref::System),
            restore_window_state: Some(true),
            default_startup_tab: Some(StartupTab::Empty),
            check_for_updates: Some(true),
            session_restore: Some(true),
            control_socket: Some(ControlSocketSetting::Off),
            server_lifetime: Some(ServerLifetime::Detached),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_lifetime_defaults_to_detached_and_parses_both_values() {
        assert_eq!(
            GeneralContent::defaults().server_lifetime,
            Some(ServerLifetime::Detached)
        );
        for (text, value) in [
            ("tiedToApp", ServerLifetime::TiedToApp),
            ("detached", ServerLifetime::Detached),
        ] {
            let parsed: GeneralContent =
                serde_json::from_str(&format!(r#"{{"serverLifetime":"{text}"}}"#)).unwrap();
            assert_eq!(parsed.server_lifetime, Some(value));
            assert_eq!(
                serde_json::to_string(&value).unwrap(),
                format!("\"{text}\"")
            );
        }
    }
}
