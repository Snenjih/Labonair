// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

use gpui::{Context, Div, InteractiveElement};
#[cfg(test)]
use labonair_commands_core::CommandDescriptor;
use serde_json::Value;

use crate::app_shell::AppShell;
use crate::menu;

/// Dispatch generic registry actions and the pane actions whose menu
/// availability depends on the active layout.
pub(crate) fn attach_action_handlers(
    mut el: Div,
    can_split: bool,
    has_split: bool,
    cx: &mut Context<AppShell>,
) -> Div {
    el = el.on_action(cx.listener(|_, action: &menu::RunCommand, _, cx| {
        labonair_commands::dispatch_user(cx, action.command, action.args.clone());
    }));

    macro_rules! on_contextual {
        ($action:path) => {
            el = el.on_action(cx.listener(|_, action: &$action, _, cx| {
                let command = menu::command_id_for_contextual_action(action)
                    .expect("contextual menu action has a registered command");
                labonair_commands::dispatch_user(cx, command, Value::Null);
            }));
        };
    }

    if can_split {
        on_contextual!(menu::SplitPaneLeft);
        on_contextual!(menu::SplitPaneRight);
        on_contextual!(menu::SplitPaneUp);
        on_contextual!(menu::SplitPaneDown);
    }
    if has_split {
        on_contextual!(menu::ClosePane);
        on_contextual!(menu::TogglePaneZoom);
    }

    el
}

#[cfg(test)]
pub(crate) fn test_command_descriptors() -> Vec<CommandDescriptor> {
    labonair_workspace::command_descriptors()
        .into_iter()
        .chain(labonair_terminal::command_provider::command_descriptors())
        .chain(labonair_snippets::command_provider::command_descriptors())
        .chain(
            labonair_panel_scm::command_provider::command_descriptors()
                .into_iter()
                .map(|(descriptor, _)| descriptor),
        )
        .chain(labonair_panel_git_graph::command_provider::command_descriptors())
        .chain(labonair_forwards::palette::execution_descriptors())
        .chain([labonair_forwards::palette::open_editor_command_descriptor()])
        .chain(labonair_hosts::command_provider::host_command_descriptors())
        .chain([
            labonair_settings::command_provider::open_descriptor(),
            labonair_command_palette::command_provider::toggle_descriptor(),
            labonair_command_palette::command_provider::open_page_descriptor(),
            labonair_command_palette::command_provider::clear_history_descriptor(),
            labonair_hosts::command_provider::new_ssh_descriptor(),
            labonair_hosts::command_provider::new_sftp_descriptor(),
            labonair_updater_ui::command_provider::command_descriptor(),
            labonair_onboarding::command_provider::command_descriptor(),
            labonair_keymap::command_provider::list_descriptor(),
            labonair_settings::config_commands::config_check_descriptor(),
            labonair_settings::config_commands::config_reload_descriptor(),
            labonair_notifications::command_provider::push_descriptor(),
            labonair_scripting::command_provider::open_init_lua_descriptor(),
            labonair_cli::path_install::command_descriptor(),
            labonair_cli::agent_skill::command_descriptor(),
        ])
        .chain(labonair_settings::command_provider::command_descriptors())
        .chain(labonair_theme::command_provider::command_descriptors())
        .chain(labonair_transfers_ui::command_provider::command_descriptors())
        .chain(labonair_panel_explorer::command_provider::command_descriptors())
        .chain([labonair_keymap::command_provider::open_descriptor()])
        .chain(crate::shell_commands::test_command_descriptors())
        .collect()
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use gpui::Task;
    use labonair_commands::{Commands, Handler};
    use labonair_commands_core::{Access, CommandDescriptor};
    use serde_json::Value;

    const SECRET_FIELDS: &[(&str, &str)] = &[
        ("password", "A password is secret authentication material."),
        (
            "passphrase",
            "A passphrase is secret authentication material.",
        ),
        ("secret", "Secrets must stay in the secret store."),
        (
            "token",
            "Tokens grant access and must stay in the secret store.",
        ),
        (
            "credential",
            "Credential contents must stay in the secret store.",
        ),
        (
            "credentials",
            "Credential contents must stay in the secret store.",
        ),
        (
            "apikey",
            "API keys grant access and must stay in the secret store.",
        ),
    ];

    const POLICY_SWITCHES: &[(&str, &str)] = &[
        (
            "block_agent_access",
            "Host access policy is configured only in the Hosts UI.",
        ),
        (
            "blockAgentAccess",
            "Keep the existing camel-case host policy spelling guarded.",
        ),
        (
            "control_socket",
            "The command socket exposes process control and stays user-disabled by default.",
        ),
        (
            "controlSocket",
            "Keep the persisted camel-case command-socket setting guarded.",
        ),
        (
            "bridgeEnabled",
            "MCP bridge access is a user-controlled security boundary.",
        ),
        (
            "bridge_token",
            "MCP bridge tokens are secret authentication material.",
        ),
        (
            "mcp*Grant*",
            "MCP grants control which external agents can access capabilities.",
        ),
    ];

    const DESTRUCTIVE_EXCEPTIONS: &[(&str, &str)] = &[
        (
            "terminal::ClearResumeReport",
            "UC-14c defines `resume clear` without a confirmation; it removes one explicit local OSC 7577 owner record and does not start or stop a process.",
        ),
    ];

    fn builtin_registry() -> Commands {
        let mut commands = Commands::default();
        for descriptor in super::test_command_descriptors() {
            let handler: Handler = Rc::new(|_, _| Task::ready(Ok(Value::Null)));
            commands
                .register(descriptor, handler)
                .unwrap_or_else(|error| panic!("built-in descriptor registry is invalid: {error}"));
        }
        commands
    }

    fn is_well_formed_id(id: &str) -> bool {
        let Some((namespace, action)) = id.split_once("::") else {
            return false;
        };
        !namespace.is_empty()
            && namespace
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte == b'_')
            && action
                .chars()
                .next()
                .is_some_and(|character| character.is_ascii_uppercase())
            && action.bytes().all(|byte| byte.is_ascii_alphanumeric())
    }

    fn normalize_name(name: &str) -> String {
        name.chars()
            .filter(char::is_ascii_alphanumeric)
            .flat_map(char::to_lowercase)
            .collect()
    }

    fn has_secret_name(name: &str) -> bool {
        let normalized = normalize_name(name);
        SECRET_FIELDS
            .iter()
            .any(|(field, _)| normalized.contains(&normalize_name(field)))
    }

    fn has_policy_switch_name(name: &str) -> bool {
        let normalized = normalize_name(name);
        POLICY_SWITCHES.iter().any(|(field, _)| {
            if *field == "mcp*Grant*" {
                normalized.contains("mcp") && normalized.contains("grant")
            } else {
                normalized.contains(&normalize_name(field))
            }
        })
    }

    fn result_property_names<'a>(schema: &'a Value, names: &mut Vec<&'a str>) {
        if let Some(properties) = schema.get("properties").and_then(Value::as_object) {
            names.extend(properties.keys().map(String::as_str));
            for property in properties.values() {
                result_property_names(property, names);
            }
        }
        if let Some(items) = schema.get("items") {
            result_property_names(items, names);
        }
    }

    fn descriptors() -> Vec<CommandDescriptor> {
        builtin_registry().descriptors().to_vec()
    }

    #[test]
    fn registry_is_complete_and_well_formed() {
        let commands = builtin_registry();
        assert!(!commands.descriptors().is_empty());

        for descriptor in commands.descriptors() {
            let id = descriptor.id.action_name();
            assert!(is_well_formed_id(id), "invalid command id `{id}`");
            assert!(
                descriptor.has_declared_classification(),
                "`{id}` does not explicitly declare Access and Scope"
            );
            #[cfg(not(debug_assertions))]
            assert!(
                !id.starts_with("debug::"),
                "debug command `{id}` leaked into release"
            );
            if descriptor.access == Access::Destructive && !descriptor.confirms {
                assert!(
                    DESTRUCTIVE_EXCEPTIONS.iter().any(|(exception, reason)| {
                        *exception == id && !reason.trim().is_empty()
                    }),
                    "destructive command `{id}` must declare confirms or a justified exception"
                );
            }
        }
    }

    #[test]
    fn no_command_accepts_secrets_or_policy_switches() {
        for descriptor in descriptors() {
            let id = descriptor.id.action_name();
            assert!(
                !has_policy_switch_name(id),
                "command id `{id}` exposes a guarded policy switch"
            );
            for argument in descriptor.args.iter() {
                assert!(
                    !has_secret_name(&argument.name),
                    "`{id}` accepts secret argument `{}`",
                    argument.name
                );
                assert!(
                    !has_policy_switch_name(&argument.name),
                    "`{id}` accepts guarded policy argument `{}`",
                    argument.name
                );
            }
            let mut result_names = Vec::new();
            let result_schema = descriptor.result.to_json_schema();
            result_property_names(&result_schema, &mut result_names);
            for name in result_names {
                assert!(
                    !has_secret_name(name),
                    "`{id}` returns secret property `{name}`"
                );
            }
        }

        let nested_schema = serde_json::json!({
            "properties": {
                "children": {
                    "type": "array",
                    "items": {
                        "properties": {"access_token": {"type": "string"}}
                    }
                }
            }
        });
        let mut nested_properties = Vec::new();
        result_property_names(&nested_schema, &mut nested_properties);
        assert!(nested_properties.iter().any(|name| has_secret_name(name)));
        assert!(has_policy_switch_name("blockAgentAccess"));
        assert!(has_policy_switch_name("settings::ControlSocket"));
        assert!(has_policy_switch_name("mcp::GrantToolAccess"));

        for (field, reason) in SECRET_FIELDS {
            assert!(!field.is_empty() && !reason.trim().is_empty());
        }
        for (field, reason) in POLICY_SWITCHES {
            assert!(!field.is_empty() && !reason.trim().is_empty());
        }
    }
}
