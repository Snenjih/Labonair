// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Composition-facing loading contract for the keymap module.
//!
//! This adapter owns the translation from command metadata to a loaded
//! keymap snapshot. It is still UI-free: GPUI installation, display hints, and
//! file watching belong to the application adapter in `labonair-shell`.

use std::collections::BTreeSet;

use labonair_commands_core::CommandDescriptor;

use crate::file::{self, EffectiveBinding, ValidationIssue};

/// Immutable result of one keymap load/reload.
#[derive(Clone, Debug, Default)]
pub struct KeymapSnapshot {
    pub effective_bindings: Vec<EffectiveBinding>,
    pub issues: Vec<ValidationIssue>,
}

impl KeymapSnapshot {
    /// Attach 1-based source locations to matching runtime Script bindings.
    pub fn apply_script_source_lines(
        &mut self,
        lines: &std::collections::BTreeMap<(String, String), usize>,
    ) {
        for binding in &mut self.effective_bindings {
            if binding.source == file::KeybindSource::Script {
                binding.source_line = lines
                    .get(&(binding.keystrokes.clone(), binding.action.clone()))
                    .copied();
            }
        }
    }
}

/// Load a keymap from descriptors supplied by a composition root. Keeping the
/// input as an iterator avoids coupling this contract to a shell dispatcher or
/// another concrete registry wrapper.
pub fn load_descriptors<'a>(
    descriptors: impl IntoIterator<Item = &'a CommandDescriptor>,
) -> KeymapSnapshot {
    load_descriptors_with_script(descriptors, &file::KeymapFile::default())
}

/// Load descriptors and merge an ephemeral script-owned keymap layer.
pub fn load_descriptors_with_script<'a>(
    descriptors: impl IntoIterator<Item = &'a CommandDescriptor>,
    script: &file::KeymapFile,
) -> KeymapSnapshot {
    let user_text = std::fs::read_to_string(file::user_keymap_path()).ok();
    load_descriptors_with_script_source(descriptors, script, user_text.as_deref())
}

/// Load descriptors and merge an ephemeral script layer with user text that
/// was read by the caller.
pub fn load_descriptors_with_script_source<'a>(
    descriptors: impl IntoIterator<Item = &'a CommandDescriptor>,
    script: &file::KeymapFile,
    user_text: Option<&str>,
) -> KeymapSnapshot {
    load_descriptors_with_script_text(descriptors, script, user_text, false)
}

/// Load descriptors and merge user text without changing reload recovery
/// state, for read-only command queries.
pub fn load_descriptors_with_script_source_readonly<'a>(
    descriptors: impl IntoIterator<Item = &'a CommandDescriptor>,
    script: &file::KeymapFile,
    user_text: Option<&str>,
) -> KeymapSnapshot {
    load_descriptors_with_script_text(descriptors, script, user_text, true)
}

fn load_descriptors_with_script_text<'a>(
    descriptors: impl IntoIterator<Item = &'a CommandDescriptor>,
    script: &file::KeymapFile,
    user_text: Option<&str>,
    readonly: bool,
) -> KeymapSnapshot {
    let descriptors = descriptors.into_iter().cloned().collect::<Vec<_>>();
    let mut known_actions = descriptors
        .iter()
        .map(|descriptor| descriptor.id.action_name())
        .collect::<BTreeSet<_>>();
    known_actions.extend(file::ARGUMENT_ACTIONS);
    known_actions.extend(crate::modes::MODE_ACTIONS);

    let owner_defaults = crate::runtime::defaults_from_descriptors(descriptors.iter());
    let effective_bindings = if readonly {
        file::effective_bindings_with_script_source_readonly(
            &known_actions,
            &owner_defaults,
            &descriptors,
            script,
            user_text,
        )
    } else {
        file::effective_bindings_with_script_source(
            &known_actions,
            &owner_defaults,
            &descriptors,
            script,
            user_text,
        )
    };
    let issues = file::last_issues();

    KeymapSnapshot {
        effective_bindings,
        issues,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use labonair_commands_core::{CommandContext, CommandId};

    #[test]
    fn load_uses_descriptor_defaults_and_returns_issues() {
        let descriptor = CommandDescriptor::new(CommandId::new("search::Toggle"), "Find", "Search")
            .with_default_binding("cmd-f", Some(CommandContext::Editor));
        let snapshot = load_descriptors([&descriptor]);

        assert!(snapshot.issues.is_empty());
        assert!(snapshot.effective_bindings.iter().any(|binding| {
            binding.action == "search::Toggle"
                && binding.keystrokes == "cmd-f"
                && binding.context.as_deref() == Some("Editor")
        }));
    }

    #[test]
    fn script_source_line_is_attached_only_to_the_matching_binding() {
        let mut snapshot = KeymapSnapshot {
            effective_bindings: vec![file::EffectiveBinding {
                keystrokes: "cmd-x".into(),
                action: "user::Example".into(),
                arg: None,
                params: None,
                context: None,
                source: file::KeybindSource::Script,
                source_line: None,
                mode: None,
                exclusive: false,
            }],
            issues: Vec::new(),
        };
        snapshot.apply_script_source_lines(&std::collections::BTreeMap::from([(
            ("cmd-x".into(), "user::Example".into()),
            17,
        )]));
        assert_eq!(snapshot.effective_bindings[0].source_line, Some(17));
    }
}
