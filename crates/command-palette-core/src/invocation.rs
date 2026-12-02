// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Who invokes a command, on what, and what comes back (ADR 0034).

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

/// The front end that issued an invocation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandOrigin {
    Key,
    Palette,
    Menu,
    Cli,
    Lua,
    Mcp,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandInvocation {
    pub target: CommandTarget,
    pub origin: CommandOrigin,
}

impl CommandInvocation {
    /// An invocation without an explicit target.
    pub fn new(origin: CommandOrigin) -> Self {
        Self {
            target: CommandTarget::default(),
            origin,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandErrorCode {
    BadArgs,
    NoTarget,
    AmbiguousTarget,
    Unavailable,
    Denied,
    Failed,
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
}

impl fmt::Display for CommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({})", self.message, self.code.as_str())
    }
}

impl std::error::Error for CommandError {}

/// Outcome of a command; commands without a payload return `Value::Null`.
pub type CommandResult = Result<Value, CommandError>;
