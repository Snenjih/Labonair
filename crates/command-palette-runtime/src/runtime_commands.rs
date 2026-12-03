// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Commands defined while the app runs (ADR 0034). Observe the
//! [`RuntimeCommands`] global to refresh anything built from the snapshot.

use gpui::{App, BorrowAppContext, Global, Window};
use labonair_command_palette_core::{
    CommandDescriptor, CommandInvocation, CommandRegistry, CommandRegistryError, CommandResult,
};
use serde_json::Value;

use crate::{CommandHandlerRegistry, TypedCommandHandler};

/// Descriptors and handlers of all runtime-registered commands.
#[derive(Clone, Default)]
pub struct RuntimeCommands {
    metadata: CommandRegistry,
    handlers: CommandHandlerRegistry,
}

impl Global for RuntimeCommands {}

impl RuntimeCommands {
    pub fn metadata(&self) -> &CommandRegistry {
        &self.metadata
    }

    pub fn handlers(&self) -> &CommandHandlerRegistry {
        &self.handlers
    }
}

/// Register one command of `source` in the `user::` or `ext_<id>::` namespace.
pub fn register_runtime_command(
    cx: &mut App,
    source: &str,
    descriptor: CommandDescriptor,
    handler: impl Fn(Value, &CommandInvocation, &mut Window, &mut App) -> CommandResult + 'static,
) -> Result<(), CommandRegistryError> {
    let id = descriptor.id;
    cx.default_global::<RuntimeCommands>();
    cx.update_global::<RuntimeCommands, _>(|commands, _| {
        commands.metadata.register_from(source, descriptor)?;
        commands
            .handlers
            .register_typed_from(source, id, handler)
            .map_err(CommandRegistryError::DuplicateId)
    })
}

/// Drop every command of `source` (before it is loaded again).
pub fn remove_runtime_source(cx: &mut App, source: &str) {
    if cx.has_global::<RuntimeCommands>() {
        cx.update_global::<RuntimeCommands, _>(|commands, _| {
            commands.metadata.remove_source(source);
            commands.handlers.remove_source(source);
        });
    }
}

/// Atomically replace one owner's complete runtime command contribution.
pub fn replace_runtime_commands(
    cx: &mut App,
    source: &str,
    contributions: Vec<(CommandDescriptor, TypedCommandHandler)>,
) -> Result<(), CommandRegistryError> {
    cx.default_global::<RuntimeCommands>();
    let mut next = cx.global::<RuntimeCommands>().clone();
    next.metadata.remove_source(source);
    next.handlers.remove_source(source);
    for (descriptor, handler) in contributions {
        let id = descriptor.id;
        next.metadata.register_from(source, descriptor)?;
        next.handlers
            .register_typed_shared_from(source, id, handler)
            .map_err(CommandRegistryError::DuplicateId)?;
    }
    cx.set_global(next);
    Ok(())
}

/// `descriptors` followed by the current runtime commands.
pub fn with_runtime_descriptors(
    mut descriptors: Vec<CommandDescriptor>,
    cx: &App,
) -> Vec<CommandDescriptor> {
    if let Some(runtime) = cx.try_global::<RuntimeCommands>() {
        descriptors.extend(runtime.metadata.snapshot());
    }
    descriptors
}
