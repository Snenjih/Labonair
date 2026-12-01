// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! UI-free command identity, descriptors, and registry.
//!
//! The registry is the product-level extension point for commands. Feature
//! modules publish descriptors here and keep their execution behaviour behind
//! typed runtime contribution registries. This crate deliberately has no GPUI
//! dependency: the palette view adapts descriptors to icons and visual
//! sub-pages separately.

use std::collections::HashMap;
use std::fmt;

mod command_id;
pub mod command_provider;
mod submenu;

pub use command_id::{
    canonical_action_name, compatibility_action_names, known_action_names, CommandId,
};
pub use submenu::{
    CommandSubmenu, PaletteAction, SubmenuAction, SubmenuDescriptor, SubmenuItem, SubmenuProvider,
    SubmenuRegistry, SubmenuSecondary, SubmenuSnapshot,
};

/// The surface or modal editor mode active in the focused tab.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum CommandContext {
    Terminal,
    Editor,
    EditorVim,
    EditorHelix,
    EditorSnippetNext,
    EditorSnippetPrevious,
    CallHierarchyPicker,
    Preview,
    /// The workspace DiffView (key context `Diff`).
    Diff,
    Sftp,
    Home,
    SshTerminal,
    /// Any pane of a tab's pane group (every pane kind); the key context
    /// `Pane` wraps each pane, so `pane::*` bindings work in any of them.
    Pane,
}

/// A visual hint that the GPUI adapter maps to its icon set.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum CommandIcon {
    Terminal,
    File,
    Copy,
    Close,
    ChevronRight,
    ChevronDown,
    Trash,
    Server,
    Folder,
    Search,
    PanelLeft,
    Square,
    Sparkles,
    Plus,
    Minus,
    Refresh,
    Command,
    GitBranch,
    Edit,
    FileCode,
    Eye,
    Check,
    PanelTop,
    PanelBottom,
    Download,
    Palette,
    SplitRight,
    SplitDown,
}

/// A default keybinding contributed by the command owner. User overrides and
/// conflict resolution remain owned by `labonair-keymap`; this value only
/// carries registration metadata across the UI-free command contract.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DefaultBinding {
    pub keystrokes: String,
    pub context: Option<CommandContext>,
}

/// Metadata published by an owning module for one command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandDescriptor {
    pub id: CommandId,
    pub title: String,
    pub section: String,
    pub aliases: Vec<String>,
    /// Owner-provided vocabulary used by Smart palette search. Unlike aliases,
    /// these terms are not alternate display names.
    pub search_terms: Vec<String>,
    pub contexts: Vec<CommandContext>,
    pub icon: CommandIcon,
    pub submenu: Option<CommandSubmenu>,
    pub default_bindings: Vec<DefaultBinding>,
}

impl CommandDescriptor {
    pub fn new(id: CommandId, title: impl Into<String>, section: impl Into<String>) -> Self {
        Self {
            id,
            title: title.into(),
            section: section.into(),
            aliases: Vec::new(),
            search_terms: Vec::new(),
            contexts: Vec::new(),
            icon: CommandIcon::Command,
            submenu: None,
            default_bindings: Vec::new(),
        }
    }

    pub fn with_contexts(mut self, contexts: &[CommandContext]) -> Self {
        self.contexts = contexts.to_vec();
        self
    }

    pub fn with_aliases(mut self, aliases: &[&str]) -> Self {
        self.aliases = aliases.iter().map(|alias| (*alias).to_string()).collect();
        self
    }

    pub fn with_search_terms(mut self, terms: &[&str]) -> Self {
        self.search_terms = terms.iter().map(|term| (*term).to_string()).collect();
        self
    }

    pub fn with_icon(mut self, icon: CommandIcon) -> Self {
        self.icon = icon;
        self
    }

    pub fn with_submenu(mut self, submenu: CommandSubmenu) -> Self {
        self.submenu = Some(submenu);
        self
    }

    pub fn with_default_binding(
        mut self,
        keystrokes: impl Into<String>,
        context: Option<CommandContext>,
    ) -> Self {
        self.default_bindings.push(DefaultBinding {
            keystrokes: keystrokes.into(),
            context,
        });
        self
    }

    pub fn is_available_in(&self, context: Option<CommandContext>) -> bool {
        match context {
            None => self.contexts.is_empty(),
            Some(active) => self.contexts.is_empty() || self.contexts.contains(&active),
        }
    }
}

/// A module can contribute one or more command descriptors without knowing
/// anything about the palette view or shell dispatch implementation.
pub trait CommandProvider {
    fn commands(&self) -> Vec<CommandDescriptor>;
}

/// Duplicate registration is a programmer/configuration error and is reported
/// explicitly so composition roots cannot silently shadow a command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandRegistryError {
    DuplicateId(CommandId),
    DuplicateSubmenu(String),
}

impl fmt::Display for CommandRegistryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DuplicateId(id) => write!(f, "command {id:?} was registered more than once"),
            Self::DuplicateSubmenu(id) => write!(f, "submenu {id:?} was registered more than once"),
        }
    }
}

impl std::error::Error for CommandRegistryError {}

/// The one source of command metadata consumed by palette, keymap, and menus.
/// Registration order is preserved; lookups by id are O(1).
#[derive(Clone, Debug, Default)]
pub struct CommandRegistry {
    commands: Vec<CommandDescriptor>,
    index: HashMap<CommandId, usize>,
}

impl CommandRegistry {
    pub fn register(&mut self, descriptor: CommandDescriptor) -> Result<(), CommandRegistryError> {
        if self.index.contains_key(&descriptor.id) {
            return Err(CommandRegistryError::DuplicateId(descriptor.id));
        }
        self.index.insert(descriptor.id, self.commands.len());
        self.commands.push(descriptor);
        Ok(())
    }

    /// Register every command of `provider` atomically: on a duplicate the
    /// registry is left unchanged.
    pub fn register_provider<P: CommandProvider>(
        &mut self,
        provider: &P,
    ) -> Result<(), CommandRegistryError> {
        let additions = provider.commands();
        let mut batch = std::collections::HashSet::new();
        if let Some(duplicate) = additions
            .iter()
            .find(|item| self.index.contains_key(&item.id) || !batch.insert(item.id))
        {
            return Err(CommandRegistryError::DuplicateId(duplicate.id));
        }
        for descriptor in additions {
            self.index.insert(descriptor.id, self.commands.len());
            self.commands.push(descriptor);
        }
        Ok(())
    }

    pub fn snapshot(&self) -> Vec<CommandDescriptor> {
        self.commands.clone()
    }

    pub fn iter(&self) -> impl Iterator<Item = &CommandDescriptor> {
        self.commands.iter()
    }

    pub fn command(&self, id: CommandId) -> Option<&CommandDescriptor> {
        self.index.get(&id).map(|index| &self.commands[*index])
    }

    pub fn available(&self, context: Option<CommandContext>) -> Vec<&CommandDescriptor> {
        self.commands
            .iter()
            .filter(|command| command.is_available_in(context))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn removed_ssh_duplicates_alias_to_the_remaining_commands() {
        for old in [
            "connections::NewSshConnection",
            "connections::NewQuickSsh",
            "connections::Connect",
        ] {
            assert_eq!(CommandId::from_action_name(old), Some(CommandId::NewSshTab));
        }
        assert_eq!(
            CommandId::from_action_name("connections::OpenSftp"),
            Some(CommandId::NewSftpTab)
        );
        assert!(!known_action_names().contains("connections::NewQuickSsh"));
    }

    use super::*;

    #[test]
    fn registry_rejects_duplicate_ids() {
        let mut registry = CommandRegistry::default();
        let descriptor = CommandDescriptor::new(CommandId::Find, "Find", "Search");
        registry
            .register(descriptor.clone())
            .expect("first registration");
        assert_eq!(
            registry.register(descriptor),
            Err(CommandRegistryError::DuplicateId(CommandId::Find))
        );
    }

    #[test]
    fn command_search_terms_are_separate_from_alternate_names() {
        let descriptor = CommandDescriptor::new(CommandId::Find, "Find", "Search")
            .with_aliases(&["Locate"])
            .with_search_terms(&["text query", "grep"]);
        assert_eq!(descriptor.aliases, ["Locate"]);
        assert_eq!(descriptor.search_terms, ["text query", "grep"]);

        let item = SubmenuItem::new(
            "file-1",
            "Open File",
            SubmenuAction::Owner(PaletteAction::new("editor", "open-file")),
        )
        .with_search_terms(&["file picker"]);
        assert_eq!(item.search_terms, ["file picker"]);
    }

    #[test]
    fn registry_filters_contexts_and_preserves_order() {
        let mut registry = CommandRegistry::default();
        registry
            .register(CommandDescriptor::new(CommandId::Find, "Find", "Search"))
            .expect("register find");
        registry
            .register(
                CommandDescriptor::new(CommandId::GoToSymbol, "Go to Symbol", "Editor")
                    .with_contexts(&[CommandContext::Editor]),
            )
            .expect("register editor command");

        let commands = registry.available(Some(CommandContext::Editor));
        assert_eq!(commands.len(), 2);
        assert_eq!(commands[0].id, CommandId::Find);
        assert_eq!(registry.available(None).len(), 1);
    }

    struct TestCommandProvider;

    impl CommandProvider for TestCommandProvider {
        fn commands(&self) -> Vec<CommandDescriptor> {
            vec![CommandDescriptor::new(
                CommandId::OpenGitGraph,
                "Open Git Graph",
                "Source Control",
            )]
        }
    }

    #[test]
    fn feature_provider_contributes_without_palette_knowledge() {
        let mut registry = CommandRegistry::default();
        registry
            .register_provider(&TestCommandProvider)
            .expect("provider registration");
        assert_eq!(registry.snapshot()[0].id, CommandId::OpenGitGraph);
    }

    #[test]
    fn legacy_keymap_alias_resolves_to_the_canonical_action() {
        assert_eq!(
            CommandId::from_action_name("settings::OpenShortcuts"),
            Some(CommandId::OpenKeymapJson)
        );
        assert_eq!(
            canonical_action_name("settings::OpenShortcuts"),
            Some("keymap::OpenKeymap")
        );
        assert!(!known_action_names().contains("settings::OpenShortcuts"));
        assert!(compatibility_action_names().contains("settings::OpenShortcuts"));
    }

    #[test]
    fn legacy_host_settings_alias_resolves_to_open_hosts() {
        assert_eq!(
            CommandId::from_action_name("connections::OpenHostSettings"),
            Some(CommandId::OpenHosts)
        );
        assert_eq!(
            canonical_action_name("connections::OpenHostSettings"),
            Some("settings::OpenHosts")
        );
        assert!(!known_action_names().contains("connections::OpenHostSettings"));
        assert!(compatibility_action_names().contains("connections::OpenHostSettings"));
    }

    #[derive(Clone)]
    struct TestSubmenu;

    impl SubmenuProvider for TestSubmenu {
        fn snapshot(&self) -> SubmenuSnapshot {
            SubmenuSnapshot {
                descriptor: SubmenuDescriptor::new(
                    "test.items",
                    "Test Items",
                    CommandSubmenu::Tabs,
                ),
                items: vec![SubmenuItem::new(
                    "one",
                    "One",
                    SubmenuAction::Owner(PaletteAction::new("test", "pick").with_arg("1")),
                )],
            }
        }
    }

    #[test]
    fn submenu_provider_returns_typed_immutable_rows() {
        let provider = TestSubmenu;
        assert_eq!(provider.snapshot().descriptor.id, "test.items");
        assert_eq!(
            provider.snapshot().items[0].action,
            SubmenuAction::Owner(PaletteAction::new("test", "pick").with_arg("1"))
        );
    }

    #[test]
    fn submenu_registry_rejects_duplicate_ids() {
        let mut registry = SubmenuRegistry::default();
        registry
            .register_provider(&TestSubmenu)
            .expect("first submenu registration");
        assert_eq!(
            registry.register_provider(&TestSubmenu),
            Err(CommandRegistryError::DuplicateSubmenu(
                "test.items".to_string()
            ))
        );
    }
}
