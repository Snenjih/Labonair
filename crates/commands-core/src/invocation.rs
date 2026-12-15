// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Who invokes a command, on what, and what comes back (ADR 0005).

use std::fmt;

use serde_json::Value;

/// Explicit target as public ids (`space:<uuid>`, `tab:<uuid>`,
/// `pane:<uuid>`). An empty target means "the focused one".
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct CommandTarget {
    pub space: Option<String>,
    pub tab: Option<String>,
    pub pane: Option<String>,
}

impl CommandTarget {
    pub fn is_empty(&self) -> bool {
        self.space.is_none() && self.tab.is_none() && self.pane.is_none()
    }
}

/// Who invokes a command: a person using the UI or a programmatic client.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Actor {
    User,
    Automation,
}

/// A target resolved to public ids, plus the SSH hosts behind it.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ResolvedTarget {
    pub space: Option<String>,
    pub tab: Option<String>,
    pub pane: Option<String>,
    pub hosts: Vec<String>,
}

/// A request to show a preview of what a command would do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewRequest {
    pub owner: &'static str,
    pub kind: &'static str,
    pub args: Vec<String>,
}

/// The answer to a confirmation prompt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Confirmed,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandErrorCode {
    BadArgs,
    NoTarget,
    AmbiguousTarget,
    Unavailable,
    Denied,
    Failed,
    /// An automation call reached a prompt it may not answer; retry with `force`.
    ConfirmationRequired,
    /// The user dismissed the confirmation; front ends show nothing.
    Cancelled,
}

impl CommandErrorCode {
    /// The stable wire name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::BadArgs => "bad_args",
            Self::NoTarget => "no_target",
            Self::AmbiguousTarget => "ambiguous_target",
            Self::Unavailable => "unavailable",
            Self::Denied => "denied",
            Self::Failed => "failed",
            Self::ConfirmationRequired => "confirmation_required",
            Self::Cancelled => "cancelled",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandError {
    pub code: CommandErrorCode,
    pub message: String,
}

impl CommandError {
    pub fn new(code: CommandErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn bad_args(message: impl Into<String>) -> Self {
        Self::new(CommandErrorCode::BadArgs, message)
    }

    pub fn no_target(message: impl Into<String>) -> Self {
        Self::new(CommandErrorCode::NoTarget, message)
    }

    pub fn ambiguous_target(message: impl Into<String>) -> Self {
        Self::new(CommandErrorCode::AmbiguousTarget, message)
    }

    pub fn unavailable(message: impl Into<String>) -> Self {
        Self::new(CommandErrorCode::Unavailable, message)
    }

    pub fn denied(message: impl Into<String>) -> Self {
        Self::new(CommandErrorCode::Denied, message)
    }

    pub fn failed(message: impl Into<String>) -> Self {
        Self::new(CommandErrorCode::Failed, message)
    }

    pub fn confirmation_required(message: impl Into<String>) -> Self {
        Self::new(CommandErrorCode::ConfirmationRequired, message)
    }

    pub fn cancelled() -> Self {
        Self::new(CommandErrorCode::Cancelled, "cancelled")
    }
}

impl fmt::Display for CommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({})", self.message, self.code.as_str())
    }
}

impl std::error::Error for CommandError {}

/// Outcome of a command; commands without a payload return `Value::Null`.
pub type CommandResult = Result<Value, CommandError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_codes_have_stable_wire_names() {
        let names: Vec<_> = [
            CommandErrorCode::BadArgs,
            CommandErrorCode::NoTarget,
            CommandErrorCode::AmbiguousTarget,
            CommandErrorCode::Unavailable,
            CommandErrorCode::Denied,
            CommandErrorCode::Failed,
            CommandErrorCode::ConfirmationRequired,
            CommandErrorCode::Cancelled,
        ]
        .map(CommandErrorCode::as_str)
        .to_vec();
        assert_eq!(
            names,
            [
                "bad_args",
                "no_target",
                "ambiguous_target",
                "unavailable",
                "denied",
                "failed",
                "confirmation_required",
                "cancelled"
            ]
        );
    }
}
