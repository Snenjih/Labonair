// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Which side of an incompatible handshake is out of date, and what the user
//! is told about it (ADR 0006).

/// Which side of an incompatible handshake is out of date (ADR 0006).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkewDirection {
    /// The running server speaks an older protocol than this app.
    HostOlder,
    /// The running server speaks a newer protocol than this app.
    AppOlder,
}

const APP_OLDER_NOTICE: &str =
    "This app is older than the running Labonair server. Update Labonair.";
const HOST_OLDER_PREFIX: &str = "The background host is older than this app; ";

impl SkewDirection {
    /// Direction from the server's and this app's [`API_REVISION`](crate::protocol::API_REVISION).
    pub fn between(host_revision: u32, app_revision: u32) -> Self {
        if host_revision > app_revision {
            Self::AppOlder
        } else {
            Self::HostOlder
        }
    }

    /// Only a host older than the app may be restarted or replaced; a newer
    /// server belongs to a newer app.
    pub fn can_restart(self) -> bool {
        self == Self::HostOlder
    }

    /// The user-facing sentence; `sessions` only matters for `HostOlder`.
    pub fn notice(self, sessions: u32) -> String {
        match self {
            Self::AppOlder => APP_OLDER_NOTICE.into(),
            Self::HostOlder => {
                let running = if sessions == 1 {
                    "1 session is running".to_string()
                } else {
                    format!("{sessions} sessions are running")
                };
                format!("{HOST_OLDER_PREFIX}{running}.")
            }
        }
    }

    /// Recover the direction from a [`Self::notice`] carried inside an error
    /// string (the SSH loading screen only has the text).
    pub fn from_text(text: &str) -> Option<Self> {
        if text.contains(APP_OLDER_NOTICE) {
            Some(Self::AppOlder)
        } else if text.contains(HOST_OLDER_PREFIX) {
            Some(Self::HostOlder)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direction_names_the_older_side() {
        assert_eq!(SkewDirection::between(10, 11), SkewDirection::HostOlder);
        assert_eq!(SkewDirection::between(12, 11), SkewDirection::AppOlder);
        assert!(SkewDirection::HostOlder.can_restart());
        assert!(!SkewDirection::AppOlder.can_restart());
    }

    #[test]
    fn notices_are_direction_specific_and_round_trip() {
        assert_eq!(
            SkewDirection::AppOlder.notice(3),
            "This app is older than the running Labonair server. Update Labonair."
        );
        assert_eq!(
            SkewDirection::HostOlder.notice(3),
            "The background host is older than this app; 3 sessions are running."
        );
        assert!(SkewDirection::HostOlder
            .notice(1)
            .contains("1 session is running"));
        for direction in [SkewDirection::HostOlder, SkewDirection::AppOlder] {
            let text = format!("x: {}", direction.notice(2));
            assert_eq!(SkewDirection::from_text(&text), Some(direction));
        }
        assert_eq!(SkewDirection::from_text("nothing"), None);
    }
}
