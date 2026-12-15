// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Onboarding command registration.

use std::rc::Rc;

use gpui::{App, Task, Window};
use labonair_commands::Commands;
use labonair_commands_core::{
    Access, CommandDescriptor, CommandError, CommandId, CommandRegistryError, ResultSchema, Scope,
};
use serde_json::Value;

/// Opens the onboarding card with every applicable step, completed or not.
pub type OpenHandler = Rc<dyn Fn(&mut Window, &mut App)>;

pub fn command_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(
        CommandId::new("app::OpenOnboarding"),
        "Onboarding: Open",
        "Application",
    )
    .with_search_terms(&["getting started", "welcome", "setup guide"])
    .with_access(Access::Change)
    .with_scope(Scope::App)
    .with_result(ResultSchema::none())
}

pub fn register_commands(
    commands: &mut Commands,
    open: OpenHandler,
) -> Result<(), CommandRegistryError> {
    commands.register(
        command_descriptor(),
        Rc::new(move |call, cx| {
            let Some(window) = call.window else {
                return Task::ready(Err(CommandError::unavailable("no window available")));
            };
            let result = window
                .update(cx, |_, window, cx| open(window, cx))
                .map_err(|_| CommandError::unavailable("the window is gone"));
            Task::ready(result.map(|()| Value::Null))
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_onboarding_is_a_registered_command() {
        let mut commands = Commands::default();
        register_commands(&mut commands, Rc::new(|_, _| {})).expect("onboarding command registers");

        let descriptor = commands
            .descriptor(CommandId::new("app::OpenOnboarding"))
            .expect("command descriptor registered");
        assert_eq!(descriptor.access, Access::Change);
        assert_eq!(descriptor.scope, Scope::App);
        assert!(commands
            .handler(CommandId::new("app::OpenOnboarding"))
            .is_some());
    }
}
