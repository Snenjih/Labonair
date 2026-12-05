// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! `general` area — startup / lifecycle behaviour. Field names carried over
//! 1:1 (camelCase serde) from the legacy `Preferences` "General" group.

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
    /// Open nothing — start on the empty-workspace surface (T17-009). The old
    /// `host-manager` value migrates here.
    #[default]
    #[serde(alias = "host-manager")]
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
        }
    }
}
