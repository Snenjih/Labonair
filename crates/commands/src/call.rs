// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

use std::rc::Rc;

use gpui::{AnyWindowHandle, App, Task};
use labonair_commands_core::{Actor, CommandResult, HostAccess, ResolvedTarget};
use serde_json::Value;

/// A validated invocation handed to a command handler.
pub struct Call {
    /// Validated arguments, always an object, with `force` removed.
    pub args: Value,
    pub actor: Actor,
    pub target: ResolvedTarget,
    /// Whether the caller named a target; `target` is filled either way.
    pub explicit_target: bool,
    pub window: Option<AnyWindowHandle>,
    pub force: bool,
    /// `HostAccess::unrestricted()` for [`Actor::User`].
    pub hosts: HostAccess,
}

/// A main-thread command handler. It starts work and returns a task; it must
/// not hold an entity borrow across an await.
pub type Handler = Rc<dyn Fn(Call, &mut App) -> Task<CommandResult>>;
