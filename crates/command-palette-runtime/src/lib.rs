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
use labonair_command_palette_core::{
    CommandDescriptor, CommandError, CommandId, CommandInvocation, CommandResult, PaletteAction,
};
use serde_json::Value;

mod runtime_commands;

pub use runtime_commands::{
    register_runtime_command, remove_runtime_source, replace_runtime_commands,
    with_runtime_descriptors, RuntimeCommands,
};

/// A main-thread command callback. Owner crates capture only the entities and
/// services they need; the shell supplies the active window and application.
pub type CommandHandler = Rc<dyn Fn(&mut Window, &mut App)>;

/// A handler that receives validated arguments (always an object) and the
/// invocation, and returns a result. It must honor `invocation.target` and not
/// move focus when one is given.
pub type TypedCommandHandler =
    Rc<dyn Fn(Value, &CommandInvocation, &mut Window, &mut App) -> CommandResult>;

#[derive(Clone)]
enum Handler {
    Plain(CommandHandler),
    Typed(TypedCommandHandler),
}

/// A validated invocation, ready to run.
pub struct PreparedCall {
    handler: Handler,
    args: Value,
    invocation: CommandInvocation,
}

impl PreparedCall {
    pub fn run(self, window: &mut Window, cx: &mut App) -> CommandResult {
        match self.handler {
            Handler::Plain(run) => {
                run(window, cx);
                Ok(Value::Null)
            }
            Handler::Typed(run) => run(self.args, &self.invocation, window, cx),
        }
    }
}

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
    fn remove(&mut self, key: &K) {
        if self.handlers.remove(key).is_some() {
            self.order.retain(|existing| existing != key);
        }
    }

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
    entries: Entries<CommandId, Handler>,
    sources: HashMap<CommandId, String>,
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
        self.entries.insert(id, Handler::Plain(Rc::new(handler)))
    }

    /// Register a handler that takes arguments and a target and returns a
    /// result.
    pub fn register_typed(
        &mut self,
        id: CommandId,
        handler: impl Fn(Value, &CommandInvocation, &mut Window, &mut App) -> CommandResult + 'static,
    ) -> Result<(), CommandId> {
        self.entries.insert(id, Handler::Typed(Rc::new(handler)))
    }

    /// [`Self::register_typed`] on behalf of a removable `source`.
    pub fn register_typed_from(
        &mut self,
        source: &str,
        id: CommandId,
        handler: impl Fn(Value, &CommandInvocation, &mut Window, &mut App) -> CommandResult + 'static,
    ) -> Result<(), CommandId> {
        self.register_typed(id, handler)?;
        self.sources.insert(id, source.to_string());
        Ok(())
    }

    /// [`Self::register_typed_from`] for a handler already held in shared form.
    pub fn register_typed_shared_from(
        &mut self,
        source: &str,
        id: CommandId,
        handler: TypedCommandHandler,
    ) -> Result<(), CommandId> {
        self.entries.insert(id, Handler::Typed(handler))?;
        self.sources.insert(id, source.to_string());
        Ok(())
    }

    /// Remove every handler contributed by `source`.
    pub fn remove_source(&mut self, source: &str) {
        let removed = self
            .sources
            .iter()
            .filter(|(_, owner)| *owner == source)
            .map(|(id, _)| *id)
            .collect::<Vec<_>>();
        for id in removed {
            self.sources.remove(&id);
            self.entries.remove(&id);
        }
    }

    /// Add the handlers of `other`; ids already present here win.
    pub fn extend_from(&mut self, other: &Self) {
        for id in &other.entries.order {
            if let Some(handler) = other.entries.handlers.get(id) {
                if self.entries.insert(*id, handler.clone()).is_ok() {
                    if let Some(source) = other.sources.get(id) {
                        self.sources.insert(*id, source.clone());
                    }
                }
            }
        }
    }

    pub fn contains(&self, id: CommandId) -> bool {
        self.entries.handlers.contains_key(&id)
    }

    /// Validate `args` against the descriptor and bind them to its handler.
    /// Zero-argument handlers reject arguments and explicit targets: they act
    /// on the focused item and would silently ignore both.
    pub fn prepare(
        &self,
        descriptor: &CommandDescriptor,
        args: &Value,
        invocation: CommandInvocation,
    ) -> Result<PreparedCall, CommandError> {
        let args = descriptor.args.validate(args)?;
        let Some(handler) = self.entries.handlers.get(&descriptor.id).cloned() else {
            return Err(CommandError::unavailable(format!(
                "`{}` cannot be run here",
                descriptor.id
            )));
        };
        if matches!(handler, Handler::Plain(_)) && !invocation.target.is_empty() {
            return Err(CommandError::unavailable(format!(
                "`{}` does not accept an explicit target",
                descriptor.id
            )));
        }
        Ok(PreparedCall {
            handler,
            args,
            invocation,
        })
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
        assert!(registry.contains(CommandId::NewTerminalTab));
    }

    #[gpui::test]
    fn typed_and_plain_handlers_run_through_one_path(cx: &mut gpui::TestAppContext) {
        use labonair_command_palette_core::{
            ArgKind, ArgSpec, CommandErrorCode, CommandOrigin, CommandTarget,
        };
        use serde_json::json;

        let id = CommandId::intern("user::Echo").expect("valid name");
        let descriptor = CommandDescriptor::new(id, "Echo", "User").with_arg(ArgSpec::required(
            "text",
            ArgKind::String,
            "Text",
        ));
        let plain = CommandDescriptor::new(CommandId::Find, "Find", "Search");
        let targeted = CommandInvocation {
            target: CommandTarget {
                pane: Some("pane:x".into()),
                ..Default::default()
            },
            origin: CommandOrigin::Cli,
        };

        let window = cx.add_empty_window();
        window.update(|window, cx| {
            register_runtime_command(cx, "test", descriptor.clone(), |args, call, _, _| {
                Ok(json!([args["text"], call.target.pane]))
            })
            .expect("runtime command");
            let mut handlers = cx.global::<RuntimeCommands>().handlers().clone();
            handlers
                .register(CommandId::Find, |_, _| {})
                .expect("plain handler");

            let call = handlers
                .prepare(&descriptor, &json!({"text": "hi"}), targeted.clone())
                .expect("valid call");
            assert_eq!(call.run(window, cx), Ok(json!(["hi", "pane:x"])));
            let error = handlers
                .prepare(&descriptor, &Value::Null, targeted.clone())
                .err()
                .expect("missing argument");
            assert_eq!(error.code, CommandErrorCode::BadArgs);

            let call = handlers
                .prepare(
                    &plain,
                    &Value::Null,
                    CommandInvocation::new(CommandOrigin::Key),
                )
                .expect("plain call");
            assert_eq!(call.run(window, cx), Ok(Value::Null));
            let error = handlers
                .prepare(&plain, &Value::Null, targeted.clone())
                .err()
                .expect("plain handlers take no target");
            assert_eq!(error.code, CommandErrorCode::Unavailable);

            assert_eq!(with_runtime_descriptors(Vec::new(), cx).len(), 1);
            remove_runtime_source(cx, "test");
            assert!(with_runtime_descriptors(Vec::new(), cx).is_empty());
            assert!(!cx.global::<RuntimeCommands>().handlers().contains(id));
        });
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

    #[gpui::test]
    fn replacing_runtime_source_is_atomic_and_removes_old_commands(cx: &mut gpui::TestAppContext) {
        let first = CommandId::intern("user::FirstScript").expect("first id");
        let duplicate = CommandId::intern("user::DuplicateScript").expect("duplicate id");
        let window = cx.add_empty_window();
        window.update(|_, cx| {
            let handler: TypedCommandHandler = Rc::new(|_, _, _, _| Ok(Value::Null));
            replace_runtime_commands(
                cx,
                "user-script",
                vec![(CommandDescriptor::new(first, "First", "User"), handler)],
            )
            .expect("initial source registers");
            assert!(cx
                .global::<RuntimeCommands>()
                .metadata()
                .command(first)
                .is_some());

            let handler: TypedCommandHandler = Rc::new(|_, _, _, _| Ok(Value::Null));
            let result = replace_runtime_commands(
                cx,
                "user-script",
                vec![
                    (
                        CommandDescriptor::new(duplicate, "One", "User"),
                        handler.clone(),
                    ),
                    (CommandDescriptor::new(duplicate, "Two", "User"), handler),
                ],
            );
            assert!(result.is_err());
            let commands = cx.global::<RuntimeCommands>();
            assert!(commands.metadata().command(first).is_some());
            assert!(commands.metadata().command(duplicate).is_none());

            replace_runtime_commands(cx, "user-script", Vec::new()).expect("clear source");
            assert!(cx
                .global::<RuntimeCommands>()
                .metadata()
                .command(first)
                .is_none());
        });
    }
}
