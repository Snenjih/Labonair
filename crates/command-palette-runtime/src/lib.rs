// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Runtime command handlers contributed by capability owners.
//!
//! [`labonair_command_palette_core`] owns command metadata. This crate owns
//! the small GPUI-facing bridge for executable contributions, without knowing
//! the application shell or any product module.

use std::collections::HashMap;
use std::rc::Rc;

use gpui::{App, Window};
use labonair_command_palette_core::{CommandId, PaletteAction};

/// A main-thread command callback. Owner crates capture only the entities and
/// services they need; the shell supplies the active window and application.
pub type CommandHandler = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(Clone)]
struct Entries<K: std::hash::Hash + Eq, H> {
    order: Vec<K>,
    handlers: HashMap<K, H>,
}

impl<K: std::hash::Hash + Eq, H> Default for Entries<K, H> {
    fn default() -> Self {
        Self {
            order: Vec::new(),
            handlers: HashMap::new(),
        }
    }
}

impl<K: std::hash::Hash + Eq + Clone, H> Entries<K, H> {
    /// Insert once; a duplicate key is returned to the caller untouched.
    fn insert(&mut self, key: K, handler: H) -> Result<(), K> {
        if self.handlers.contains_key(&key) {
            return Err(key);
        }
        self.order.push(key.clone());
        self.handlers.insert(key, handler);
        Ok(())
    }
}

/// Registry for executable command contributions (O(1) lookup by id).
#[derive(Clone, Default)]
pub struct CommandHandlerRegistry {
    entries: Entries<CommandId, CommandHandler>,
}

/// A callback supplied by one capability owner for its dynamic palette
/// actions. Returning `true` claims the action.
pub type PaletteActionHandler = Rc<dyn Fn(&PaletteAction, &mut Window, &mut App) -> bool>;

/// Registry for executable dynamic-palette contributions.
///
/// Actions are routed by [`PaletteAction::owner`], so exactly one owner is
/// asked to handle an action (no try-everyone chain). The registry knows
/// neither the shell nor any feature entity; each owner registers one handler
/// and captures only its own entities/services.
#[derive(Clone, Default)]
pub struct PaletteActionHandlerRegistry {
    entries: Entries<&'static str, PaletteActionHandler>,
}

impl PaletteActionHandlerRegistry {
    /// Register the handler of one owner. A second registration for the same
    /// owner is rejected so ownership stays unambiguous.
    pub fn register(
        &mut self,
        owner: &'static str,
        handler: impl Fn(&PaletteAction, &mut Window, &mut App) -> bool + 'static,
    ) -> Result<(), &'static str> {
        self.entries.insert(owner, Rc::new(handler))
    }

    /// Route `action` to its owner, returning whether the owner claimed it.
    pub fn dispatch(&self, action: &PaletteAction, window: &mut Window, cx: &mut App) -> bool {
        match self.entries.handlers.get(action.owner()) {
            Some(handler) => handler(action, window, cx),
            None => false,
        }
    }

    /// Owner names in registration order (composition diagnostics and tests).
    pub fn owners(&self) -> impl Iterator<Item = &str> {
        self.entries.order.iter().copied()
    }
}

impl CommandHandlerRegistry {
    /// Register one owner-provided handler. Duplicate IDs are rejected so a
    /// command cannot silently acquire two different behaviors.
    pub fn register(
        &mut self,
        id: CommandId,
        handler: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Result<(), CommandId> {
        self.entries.insert(id, Rc::new(handler))
    }

    /// Find an executable handler by its stable command ID.
    pub fn handler(&self, id: CommandId) -> Option<CommandHandler> {
        self.entries.handlers.get(&id).cloned()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.handlers.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_handlers_are_rejected() {
        let mut registry = CommandHandlerRegistry::default();
        registry
            .register(CommandId::NewTerminalTab, |_window, _cx| {})
            .unwrap();
        assert_eq!(
            registry
                .register(CommandId::NewTerminalTab, |_window, _cx| {})
                .unwrap_err(),
            CommandId::NewTerminalTab
        );
        assert!(registry.handler(CommandId::NewTerminalTab).is_some());
    }

    #[test]
    fn palette_action_owners_are_unique_and_ordered() {
        let mut registry = PaletteActionHandlerRegistry::default();
        registry
            .register("unrelated", |_action, _window, _cx| false)
            .unwrap();
        registry
            .register("owner", |_action, _window, _cx| true)
            .unwrap();
        assert_eq!(
            registry.register("owner", |_action, _window, _cx| true),
            Err("owner")
        );
        assert_eq!(
            registry.owners().collect::<Vec<_>>(),
            ["unrelated", "owner"]
        );
    }
}
