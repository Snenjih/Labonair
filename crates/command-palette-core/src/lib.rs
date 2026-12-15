// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Palette presentation contract: submenu pages and command-backed rows,
//! and the values the palette and workspace views share. Command identity and
//! the registry live in `labonair-commands-core`.

mod presentation;
mod submenu;

pub mod command_ids;

pub use presentation::{KeybindDisplay, PaletteTabRow, PaletteWorkspace};
pub use submenu::{
    CommandSubmenu, SubmenuAction, SubmenuDescriptor, SubmenuItem, SubmenuProvider,
    SubmenuRegistry, SubmenuRegistryError, SubmenuSecondary, SubmenuSnapshot,
};

#[cfg(test)]
mod tests {
    use super::*;
    use labonair_commands_core::{CommandDescriptor, CommandId};

    #[test]
    fn command_search_terms_are_separate_from_alternate_names() {
        let descriptor = CommandDescriptor::new(CommandId::new("search::Toggle"), "Find", "Search")
            .with_aliases(&["Locate"])
            .with_search_terms(&["text query", "grep"]);
        assert_eq!(descriptor.aliases, ["Locate"]);
        assert_eq!(descriptor.search_terms, ["text query", "grep"]);

        let item = SubmenuItem::new(
            "file-1",
            "Open File",
            SubmenuAction::Run {
                id: CommandId::new("editor::OpenFile"),
                args: serde_json::Value::Null,
                target: labonair_commands_core::CommandTarget::default(),
            },
        )
        .with_search_terms(&["file picker"]);
        assert_eq!(item.search_terms, ["file picker"]);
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
                    SubmenuAction::Run {
                        id: CommandId::new("test::Pick"),
                        args: serde_json::json!({"value": "1"}),
                        target: labonair_commands_core::CommandTarget::default(),
                    },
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
            SubmenuAction::Run {
                id: CommandId::new("test::Pick"),
                args: serde_json::json!({"value": "1"}),
                target: labonair_commands_core::CommandTarget::default(),
            }
        );
    }

    #[test]
    fn submenu_registry_rejects_duplicate_ids() {
        let mut registry = SubmenuRegistry::default();
        registry
            .register_provider(&TestSubmenu)
            .expect("first submenu registration");
        let error = registry
            .register_provider(&TestSubmenu)
            .expect_err("duplicate submenu id");
        assert_eq!(error.id(), "test.items");
    }
}
