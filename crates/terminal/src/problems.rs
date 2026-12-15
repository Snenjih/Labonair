// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Blocking problem specs of a hosted terminal pane's link (ADR 0004). The
//! recovery action depends on the link state and is added by the pane.

use labonair_problems::{ActionSpec, Disposition, ProblemSpec, Severity};

pub const SHOW_LOG: &str = "host.show_log";
pub const CLOSE_PANE: &str = "pane.close";

const LOG_AND_CLOSE: &[ActionSpec] = &[
    ActionSpec {
        id: SHOW_LOG,
        label: "Show log",
        primary: false,
    },
    ActionSpec {
        id: CLOSE_PANE,
        label: "Close pane",
        primary: false,
    },
];

macro_rules! blocking {
    ($name:ident, $id:literal, $sev:ident, $title:expr) => {
        pub static $name: ProblemSpec = ProblemSpec {
            id: $id,
            severity: Severity::$sev,
            disposition: Disposition::Blocking,
            title: $title,
            detail: "",
            actions: LOG_AND_CLOSE,
            has_log: true,
        };
    };
}

blocking!(
    HOST_RECONNECTING,
    "host.reconnecting",
    Info,
    "Reconnecting to the background host"
);
blocking!(
    HOST_DETACHED,
    "host.detached",
    Info,
    "Not connected to the background host"
);
blocking!(
    HOST_STOPPED,
    "host.stopped",
    Warning,
    "The background host stopped"
);
blocking!(
    SESSION_ENDED,
    "host.session_ended",
    Error,
    "The session ended"
);
blocking!(
    HOST_INCOMPATIBLE,
    "host.incompatible",
    Error,
    "The background host is incompatible"
);
