// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Updater-owned command registration.

use gpui::{Entity, Task};
use labonair_commands::Commands;
use labonair_commands_core::{
    Access, CommandDescriptor, CommandIcon, CommandId, CommandRegistryError, ResultSchema, Scope,
};
use serde_json::Value;

use crate::UpdaterView;

pub fn command_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(
        CommandId::new("app::CheckForUpdates"),
        "Check for Updates…",
        "Application",
    )
    .with_search_terms(&["update app", "new version", "upgrade"])
    .with_icon(CommandIcon::Download)
    .with_access(Access::Change)
    .with_scope(Scope::App)
    .with_result(ResultSchema::none())
}

pub fn register_commands(
    commands: &mut Commands,
    updater: &Entity<UpdaterView>,
) -> Result<(), CommandRegistryError> {
    let updater = updater.clone();
    commands.register(
        command_descriptor(),
        std::rc::Rc::new(move |_call, cx| {
            updater.update(cx, |updater, cx| updater.run_check(true, cx));
            Task::ready(Ok(Value::Null))
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AppContext as _, TestAppContext};

    #[gpui::test]
    fn check_for_updates_is_a_registered_command(cx: &mut TestAppContext) {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let updater = cx.update(|cx| {
            labonair_notifications::init(cx);
            let theme = cx.new(|_| labonair_theme::ThemeStore::new(gpui::WindowAppearance::Dark));
            cx.new(|cx| UpdaterView::new(runtime.handle().clone(), theme, cx))
        });
        let mut commands = Commands::default();
        register_commands(&mut commands, &updater).expect("updater command registers");

        let descriptor = commands
            .descriptor(CommandId::new("app::CheckForUpdates"))
            .expect("command descriptor registered");
        assert_eq!(descriptor.access, Access::Change);
        assert_eq!(descriptor.scope, Scope::App);
        assert!(commands
            .handler(CommandId::new("app::CheckForUpdates"))
            .is_some());
    }
}
