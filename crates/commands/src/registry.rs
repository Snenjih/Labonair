// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

use std::collections::HashMap;
use std::rc::Rc;

use gpui::{App, Global, Task};
use labonair_commands_core::{
    is_runtime_action_name, CommandDescriptor, CommandError, CommandId, CommandRegistryError,
};
use serde_json::Value;

use crate::Handler;

/// Reads the current ON/OFF value of a toggle command; `None` while the value
/// cannot be read.
pub type ToggleState = Rc<dyn Fn(&App) -> Option<bool>>;

/// Flips the value behind a toggle command.
pub type ToggleFlip = Rc<dyn Fn(&mut App) -> Result<(), String>>;

/// Descriptors and handlers of every command, registered together.
///
/// Built-in commands use [`Self::register`]; commands defined while the app
/// runs use [`Self::register_runtime`] / [`Self::replace_runtime`] under a
/// named source. [`Self::revision`] increases on every change so views built
/// from the descriptors know when to refresh.
#[derive(Clone, Default)]
pub struct Commands {
    descriptors: Vec<CommandDescriptor>,
    index: HashMap<CommandId, usize>,
    handlers: HashMap<CommandId, Handler>,
    names: HashMap<&'static str, CommandId>,
    sources: HashMap<CommandId, String>,
    toggles: HashMap<CommandId, ToggleState>,
    revision: u64,
}

impl Global for Commands {}

impl Commands {
    pub fn register(
        &mut self,
        descriptor: CommandDescriptor,
        handler: Handler,
    ) -> Result<(), CommandRegistryError> {
        let id = descriptor.id;
        self.insert_descriptor(descriptor)?;
        self.insert_handler(id, handler);
        Ok(())
    }

    /// Registers a command that flips one boolean and reports its value, so the
    /// palette can show ON/OFF. The owner of the value supplies both closures.
    pub fn register_toggle(
        &mut self,
        descriptor: CommandDescriptor,
        state: ToggleState,
        flip: ToggleFlip,
    ) -> Result<(), CommandRegistryError> {
        let id = descriptor.id;
        let handler: Handler = Rc::new(move |_, cx| {
            Task::ready(flip(cx).map(|()| Value::Null).map_err(CommandError::failed))
        });
        self.register(descriptor, handler)?;
        self.toggles.insert(id, state);
        Ok(())
    }

    /// ON/OFF value of a toggle command; `None` for any other command.
    pub fn toggle_state(&self, id: CommandId, cx: &App) -> Option<bool> {
        self.toggles.get(&id).and_then(|state| state(cx))
    }

    pub fn register_runtime(
        &mut self,
        source: &str,
        descriptor: CommandDescriptor,
        handler: Handler,
    ) -> Result<(), CommandRegistryError> {
        let id = descriptor.id;
        if !is_runtime_action_name(id.action_name()) {
            return Err(CommandRegistryError::ReservedNamespace(id));
        }
        self.insert_descriptor(descriptor)?;
        self.sources.insert(id, source.to_string());
        self.insert_handler(id, handler);
        Ok(())
    }

    /// Replace the complete contribution of `source`. On any invalid item the
    /// previous set stays untouched.
    pub fn replace_runtime(
        &mut self,
        source: &str,
        items: Vec<(CommandDescriptor, Handler)>,
    ) -> Result<(), CommandRegistryError> {
        let mut next = self.clone();
        next.drop_source(source);
        for (descriptor, handler) in items {
            next.register_runtime(source, descriptor, handler)?;
        }
        next.revision = self.revision + 1;
        *self = next;
        Ok(())
    }

    pub fn remove_source(&mut self, source: &str) {
        if self.drop_source(source) {
            self.revision += 1;
        }
    }

    pub fn descriptor(&self, id: CommandId) -> Option<&CommandDescriptor> {
        self.index.get(&id).map(|index| &self.descriptors[*index])
    }

    /// Resolves built-in and runtime names alike.
    pub fn descriptor_by_name(&self, name: &str) -> Option<&CommandDescriptor> {
        self.names.get(name).and_then(|id| self.descriptor(*id))
    }

    pub fn descriptors(&self) -> &[CommandDescriptor] {
        &self.descriptors
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn handler(&self, id: CommandId) -> Option<&Handler> {
        self.handlers.get(&id)
    }

    fn insert_handler(&mut self, id: CommandId, handler: Handler) {
        self.handlers.insert(id, handler);
        self.names.insert(id.action_name(), id);
        self.revision += 1;
    }

    fn insert_descriptor(
        &mut self,
        descriptor: CommandDescriptor,
    ) -> Result<(), CommandRegistryError> {
        let id = descriptor.id;
        if !descriptor.has_declared_classification() {
            return Err(CommandRegistryError::IncompleteClassification(id));
        }
        if self.index.contains_key(&id) {
            return Err(CommandRegistryError::DuplicateId(id));
        }
        self.index.insert(id, self.descriptors.len());
        self.descriptors.push(descriptor);
        Ok(())
    }

    fn drop_source(&mut self, source: &str) -> bool {
        let removed = self
            .descriptors
            .iter()
            .map(|descriptor| descriptor.id)
            .filter(|id| self.sources.get(id).is_some_and(|owner| owner == source))
            .collect::<Vec<_>>();
        if !removed.is_empty() {
            self.descriptors
                .retain(|descriptor| !removed.contains(&descriptor.id));
            self.sources.retain(|id, _| !removed.contains(id));
            self.index = self
                .descriptors
                .iter()
                .enumerate()
                .map(|(index, descriptor)| (descriptor.id, index))
                .collect();
        }
        for id in &removed {
            self.handlers.remove(id);
            self.names.remove(id.action_name());
        }
        !removed.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use gpui::{BorrowAppContext, Task};
    use labonair_commands_core::{Access, Scope};
    use serde_json::Value;

    use super::*;

    fn handler() -> Handler {
        std::rc::Rc::new(|_, _| Task::ready(Ok(Value::Null)))
    }

    fn classified(id: CommandId) -> CommandDescriptor {
        CommandDescriptor::new(id, "Title", "Section")
            .with_access(Access::Read)
            .with_scope(Scope::App)
    }

    fn runtime(name: &str) -> CommandDescriptor {
        classified(CommandId::intern(name).expect("runtime name"))
    }

    #[gpui::test]
    fn toggle_commands_flip_their_value_and_report_it(cx: &mut gpui::TestAppContext) {
        use std::cell::Cell;

        let value = Rc::new(Cell::new(false));
        let id = CommandId::new("view::ToggleThing");
        let mut commands = Commands::default();
        commands
            .register_toggle(
                classified(id),
                {
                    let value = value.clone();
                    Rc::new(move |_| Some(value.get()))
                },
                {
                    let value = value.clone();
                    Rc::new(move |_| {
                        value.set(!value.get());
                        Ok(())
                    })
                },
            )
            .expect("toggle registers");
        let handler = commands.handler(id).expect("handler").clone();
        cx.update(|cx| {
            assert_eq!(commands.toggle_state(id, cx), Some(false));
            assert_eq!(commands.toggle_state(CommandId::new("a::B"), cx), None);
            drop(handler(
                crate::Call {
                    args: Value::Null,
                    actor: labonair_commands_core::Actor::User,
                    target: Default::default(),
                    explicit_target: false,
                    window: None,
                    force: false,
                    hosts: labonair_commands_core::HostAccess::unrestricted(),
                },
                cx,
            ));
            assert_eq!(commands.toggle_state(id, cx), Some(true));
        });
    }

    #[test]
    fn register_rejects_duplicate_ids() {
        let mut commands = Commands::default();
        commands
            .register(classified(CommandId::new("search::Toggle")), handler())
            .expect("first registration");
        assert_eq!(
            commands.register(classified(CommandId::new("search::Toggle")), handler()),
            Err(CommandRegistryError::DuplicateId(CommandId::new(
                "search::Toggle"
            )))
        );
        assert_eq!(commands.descriptors().len(), 1);
    }

    #[test]
    fn register_rejects_omitted_or_partial_classification() {
        let mut commands = Commands::default();
        let id = CommandId::new("search::Toggle");
        let descriptor = CommandDescriptor::new(id, "Find", "Search");
        let revision = commands.revision();

        for descriptor in [
            descriptor.clone(),
            descriptor.clone().with_access(Access::Read),
            descriptor.clone().with_scope(Scope::App),
        ] {
            assert_eq!(
                commands.register(descriptor, handler()),
                Err(CommandRegistryError::IncompleteClassification(id))
            );
        }

        assert!(commands.descriptors().is_empty());
        assert_eq!(commands.revision(), revision);
        commands
            .register(classified(id), handler())
            .expect("explicit access and scope");
        assert!(commands
            .descriptor(id)
            .unwrap()
            .has_declared_classification());
    }

    #[test]
    fn runtime_commands_must_use_reserved_namespaces() {
        let mut commands = Commands::default();
        assert_eq!(
            commands.register_runtime(
                "lua",
                classified(CommandId::new("search::Toggle")),
                handler()
            ),
            Err(CommandRegistryError::ReservedNamespace(CommandId::new(
                "search::Toggle"
            )))
        );
        assert!(CommandId::intern("tab::Sneaky").is_err());
        commands
            .register_runtime("lua", runtime("user::Reserved"), handler())
            .expect("user namespace");
        commands
            .register_runtime("ext", runtime("ext_demo::Reserved"), handler())
            .expect("extension namespace");
    }

    #[test]
    fn replace_runtime_keeps_the_old_set_when_an_item_is_invalid() {
        let mut commands = Commands::default();
        commands
            .replace_runtime("lua", vec![(runtime("user::Old"), handler())])
            .expect("initial set");
        let revision = commands.revision();

        let invalid = classified(CommandId::new("tab::Reserved"));
        let result = commands.replace_runtime(
            "lua",
            vec![(runtime("user::New"), handler()), (invalid, handler())],
        );
        assert!(matches!(
            result,
            Err(CommandRegistryError::ReservedNamespace(_))
        ));
        assert!(commands.descriptor_by_name("user::Old").is_some());
        assert!(commands.descriptor_by_name("user::New").is_none());
        assert_eq!(commands.descriptors().len(), 1);
        assert_eq!(commands.revision(), revision);
    }

    #[test]
    fn revision_increases_on_every_change() {
        let mut commands = Commands::default();
        let mut seen = commands.revision();
        let mut advance = |commands: &Commands| {
            assert!(commands.revision() > seen);
            seen = commands.revision();
        };
        commands
            .register(classified(CommandId::new("search::Toggle")), handler())
            .expect("register");
        advance(&commands);
        commands
            .register_runtime("lua", runtime("user::Rev"), handler())
            .expect("register runtime");
        advance(&commands);
        commands
            .replace_runtime("lua", vec![(runtime("user::Rev2"), handler())])
            .expect("replace");
        advance(&commands);
        commands.remove_source("lua");
        advance(&commands);
    }

    #[test]
    fn remove_source_drops_its_commands() {
        let mut commands = Commands::default();
        commands
            .register(classified(CommandId::new("search::Toggle")), handler())
            .expect("builtin");
        commands
            .register_runtime("lua", runtime("user::Gone"), handler())
            .expect("runtime");
        commands.remove_source("lua");
        assert!(commands.descriptor_by_name("user::Gone").is_none());
        assert!(commands
            .handler(CommandId::intern("user::Gone").unwrap())
            .is_none());
        assert!(commands
            .descriptor(CommandId::new("search::Toggle"))
            .is_some());
        commands
            .register_runtime("lua", runtime("user::Gone"), handler())
            .expect("name is free again");
    }

    #[gpui::test]
    fn descriptor_by_name_resolves_registered_and_runtime_commands(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            cx.set_global(Commands::default());
            cx.update_global::<Commands, _>(|commands, _| {
                commands
                    .register(classified(CommandId::new("search::Toggle")), handler())
                    .expect("builtin");
                commands
                    .register_runtime("lua", runtime("user::ByName"), handler())
                    .expect("runtime");
            });
            let commands = cx.global::<Commands>();
            assert_eq!(
                commands.descriptor_by_name("search::Toggle").map(|d| d.id),
                Some(CommandId::new("search::Toggle"))
            );
            assert_eq!(
                commands.descriptor_by_name("user::ByName").map(|d| d.id),
                Some(CommandId::intern("user::ByName").unwrap())
            );
            assert!(commands.descriptor_by_name("user::Missing").is_none());
        });
    }
}
