// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! `automation` area — user-only local automation control policy.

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

#[derive(
    Clone, Debug, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema, MergeFrom,
)]
#[serde(default, rename_all = "camelCase")]
pub struct AutomationContent {
    /// Enables the same-user local Unix control socket.
    pub control_socket: Option<ControlSocketSetting>,
}

impl AutomationContent {
    pub fn defaults() -> Self {
        Self {
            control_socket: Some(ControlSocketSetting::Off),
        }
    }
}
