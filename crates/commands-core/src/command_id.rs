// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Open command identity (ADR 0005).
//!
//! A [`CommandId`] is the stable, persisted action name of a command
//! (`"tab::NewTerminal"`). It is an open value: any owner crate may define its
//! own ids with [`CommandId::new`] without touching this crate, and the
//! name *is* the identity, so there is no second name table to keep in sync.

use std::collections::HashSet;
use std::fmt;
use std::sync::{Mutex, OnceLock, PoisonError};

/// A runtime command name that is not `user::Name` or `ext_<id>::Name`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandNameError(pub String);

impl fmt::Display for CommandNameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "`{}` is not a `user::Name` or `ext_<id>::Name` command name",
            self.0
        )
    }
}

impl std::error::Error for CommandNameError {}

/// Whether `name` is a well-formed id in a runtime namespace (ADR 0005 shape).
pub fn is_runtime_action_name(name: &str) -> bool {
    let Some((namespace, action)) = name.split_once("::") else {
        return false;
    };
    let runtime = namespace == "user"
        || namespace.strip_prefix("ext_").is_some_and(|id| {
            !id.is_empty() && id.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
        });
    runtime
        && action.starts_with(|c: char| c.is_ascii_uppercase())
        && action.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// Stable identity of a command. See the module docs.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CommandId(&'static str);

impl fmt::Debug for CommandId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "CommandId({})", self.0)
    }
}

impl fmt::Display for CommandId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl CommandId {
    /// Define an owner-local id. `name` is the persisted action name and must
    /// be `namespace::Action` shaped; uniqueness is enforced at registration.
    pub const fn new(name: &'static str) -> Self {
        Self(name)
    }

    /// Id of a runtime-defined command (`user::Name`, `ext_<id>::Name`). The
    /// name is leaked once per unique value and reused afterwards, so reloads
    /// do not grow memory (ADR 0005).
    pub fn intern(name: &str) -> Result<Self, CommandNameError> {
        if !is_runtime_action_name(name) {
            return Err(CommandNameError(name.to_string()));
        }
        static NAMES: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();
        // The set only ever gains complete entries, so a poisoned lock is safe.
        let mut names = NAMES
            .get_or_init(Mutex::default)
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(existing) = names.get(name) {
            return Ok(Self(existing));
        }
        let leaked: &'static str = Box::leak(name.to_string().into_boxed_str());
        names.insert(leaked);
        Ok(Self(leaked))
    }

    /// The persisted action name (also the keymap action string).
    pub const fn action_name(self) -> &'static str {
        self.0
    }
}
