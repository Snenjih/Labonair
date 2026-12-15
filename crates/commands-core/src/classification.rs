// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Command classification and host policy (ADR 0005).

use std::collections::HashSet;

/// What a command may do to the world.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Read,
    Change,
    Destructive,
    Execute,
}

impl Access {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Change => "change",
            Self::Destructive => "destructive",
            Self::Execute => "execute",
        }
    }
}

/// How far a command reaches and what target it resolves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    App,
    Window,
    Space,
    Tab,
    Pane,
    Terminal,
    Editor,
}

impl Scope {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::App => "app",
            Self::Window => "window",
            Self::Space => "space",
            Self::Tab => "tab",
            Self::Pane => "pane",
            Self::Terminal => "terminal",
            Self::Editor => "editor",
        }
    }
}

/// How far an action affects targets beyond the item it names.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HostReach {
    #[default]
    Target,
    PaneSiblings,
    TabSiblings,
    SpaceContents,
}

/// Which SSH hosts an automation call may reach.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostAccess {
    Unrestricted,
    Restricted {
        known: HashSet<String>,
        blocked: HashSet<String>,
    },
}

impl HostAccess {
    pub fn unrestricted() -> Self {
        Self::Unrestricted
    }

    pub fn restricted(
        known: impl IntoIterator<Item = String>,
        blocked: impl IntoIterator<Item = String>,
    ) -> Self {
        Self::Restricted {
            known: known.into_iter().collect(),
            blocked: blocked.into_iter().collect(),
        }
    }

    /// A host is allowed when it is known and not blocked.
    pub fn allows(&self, host: &str) -> bool {
        match self {
            Self::Unrestricted => true,
            Self::Restricted { known, blocked } => known.contains(host) && !blocked.contains(host),
        }
    }
}
