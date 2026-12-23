// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Hosts-owned command metadata.

use crate::HostPickerRow;

use labonair_command_palette_core::{
    CommandSubmenu, SubmenuAction, SubmenuDescriptor, SubmenuItem, SubmenuSecondary,
    SubmenuSnapshot,
};
use labonair_commands_core::{
    Access, ArgKind, ArgSemantics, ArgSpec, CommandDescriptor, CommandIcon, CommandId,
    ResultSchema, Scope,
};

use crate::command_ids;

/// Row action opening `host_id` over SFTP (`sftp`) or SSH.
pub fn connect_host_action(host_id: &str, sftp: bool) -> SubmenuAction {
    SubmenuAction::Run {
        id: if sftp {
            command_ids::NEW_SFTP_TAB
        } else {
            command_ids::NEW_SSH_TAB
        },
        args: serde_json::json!({"host": host_id}),
        target: labonair_commands_core::CommandTarget::default(),
    }
}

/// Build a host picker snapshot. The primary action is SSH (or SFTP when
/// `sftp_primary`); the other protocol is the typed `Shift+Enter` secondary.
pub fn host_submenu(
    id: &str,
    title: &str,
    submenu: CommandSubmenu,
    sftp_primary: bool,
    rows: impl IntoIterator<Item = HostPickerRow>,
) -> SubmenuSnapshot {
    SubmenuSnapshot {
        descriptor: SubmenuDescriptor::new(id, title, submenu)
            .with_icon(CommandIcon::Server)
            .with_placeholder("Search hosts\u{2026}")
            .with_empty_hint("No hosts configured yet"),
        items: rows
            .into_iter()
            .map(|row| {
                let secondary = SubmenuSecondary {
                    label: if sftp_primary {
                        "Open SSH"
                    } else {
                        "Open SFTP"
                    }
                    .to_string(),
                    action: connect_host_action(&row.id, !sftp_primary),
                };
                SubmenuItem::new(
                    row.id.clone(),
                    row.name,
                    connect_host_action(&row.id, sftp_primary),
                )
                .with_subtitle(row.subtitle)
                .with_search_terms(&["ssh", "sftp", "remote host", "connection"])
                .with_secondary(secondary)
            })
            .collect(),
    }
}

fn host_arg() -> ArgSpec {
    ArgSpec {
        semantics: ArgSemantics::HostId,
        ..ArgSpec::optional(
            "host",
            ArgKind::String,
            "Saved host id; absent opens the host picker",
        )
    }
}

fn new_tab_result() -> ResultSchema {
    ResultSchema::object([
        ("space", ResultSchema::any()),
        ("tab", ResultSchema::string()),
        ("pane", ResultSchema::string()),
    ])
}

fn host_command_descriptor(id: CommandId, title: &str, arg: ArgSpec) -> CommandDescriptor {
    CommandDescriptor::new(id, title, "Hosts")
        .with_arg(arg)
        .with_access(Access::Change)
        .with_scope(Scope::App)
}

pub fn host_command_descriptors() -> Vec<CommandDescriptor> {
    vec![
        edit_descriptor(),
        duplicate_descriptor(),
        delete_descriptor(),
        delete_group_descriptor(),
        delete_credential_descriptor(),
    ]
}

fn host_id_arg() -> ArgSpec {
    ArgSpec {
        semantics: ArgSemantics::HostId,
        ..ArgSpec::required("host", ArgKind::String, "Saved host id")
    }
}

pub fn edit_descriptor() -> CommandDescriptor {
    host_command_descriptor(command_ids::HOST_EDIT, "Host: Edit", host_id_arg())
}

pub fn duplicate_descriptor() -> CommandDescriptor {
    host_command_descriptor(
        command_ids::HOST_DUPLICATE,
        "Host: Duplicate",
        host_id_arg(),
    )
    .with_result(ResultSchema::object([("host", ResultSchema::string())]))
}

pub fn delete_descriptor() -> CommandDescriptor {
    host_command_descriptor(command_ids::HOST_DELETE, "Host: Delete", host_id_arg())
        .with_access(Access::Destructive)
        .confirms()
}

pub fn delete_group_descriptor() -> CommandDescriptor {
    host_command_descriptor(
        command_ids::HOST_DELETE_GROUP,
        "Host: Delete Group",
        ArgSpec::required("group", ArgKind::String, "Saved host group id"),
    )
    .with_access(Access::Destructive)
    .confirms()
}

pub fn delete_credential_descriptor() -> CommandDescriptor {
    host_command_descriptor(
        command_ids::HOST_DELETE_CREDENTIAL,
        "Host: Delete Credential",
        ArgSpec::required("id", ArgKind::String, "Saved credential id"),
    )
    .with_access(Access::Destructive)
    .confirms()
}

/// Descriptor for opening a saved SSH host or the SSH host picker.
pub fn new_ssh_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(command_ids::NEW_SSH_TAB, "New SSH Tab", "Connections")
        .with_arg(host_arg())
        .with_arg(ArgSpec::optional(
            "cwd",
            ArgKind::String,
            "Absolute remote directory the shell changes into once connected",
        ))
        .with_search_terms(&["connect ssh", "remote terminal"])
        .with_icon(CommandIcon::Terminal)
        .without_palette_row()
        .with_access(Access::Execute)
        .with_scope(Scope::App)
        .with_result(new_tab_result())
}

/// Descriptor for opening a saved SFTP host or the SFTP host picker.
pub fn new_sftp_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(command_ids::NEW_SFTP_TAB, "New SFTP Tab", "Connections")
        .with_arg(host_arg())
        .with_search_terms(&["sftp files", "remote file browser"])
        .with_icon(CommandIcon::Folder)
        .without_palette_row()
        .with_access(Access::Execute)
        .with_scope(Scope::App)
        .with_result(new_tab_result())
}

/// `settings::OpenHosts`: the Hosts page of the Settings window.
pub const OPEN: CommandId = CommandId::new("settings::OpenHosts");

pub fn open_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(OPEN, "Open Hosts", "Connections")
        .with_search_terms(&["servers", "ssh connections", "remote hosts"])
        .with_icon(CommandIcon::Server)
        .without_palette_row()
        .with_access(Access::Change)
        .with_scope(Scope::App)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_rows_keep_canonical_identity_and_sftp_secondary_action() {
        let snapshot = host_submenu(
            "hosts",
            "Hosts",
            CommandSubmenu::Hosts,
            false,
            [HostPickerRow {
                id: "prod".to_string(),
                name: "Production".to_string(),
                subtitle: "deploy@prod.example.com:22".to_string(),
                icon: None,
            }],
        );
        let row = &snapshot.items[0];

        assert_eq!(row.title, "Production");
        assert_eq!(row.subtitle.as_deref(), Some("deploy@prod.example.com:22"));
        assert_eq!(row.action, connect_host_action("prod", false));
        assert_eq!(
            row.secondary.as_ref().map(|secondary| &secondary.action),
            Some(&connect_host_action("prod", true))
        );
    }

    #[test]
    fn sftp_picker_makes_sftp_primary_and_ssh_secondary() {
        let row = HostPickerRow {
            id: "h".into(),
            name: "H".into(),
            subtitle: String::new(),
            icon: None,
        };
        let snapshot = host_submenu(
            "sftp-hosts",
            "SFTP Hosts",
            CommandSubmenu::SftpHosts,
            true,
            [row],
        );
        let item = &snapshot.items[0];
        assert_eq!(item.action, connect_host_action("h", true));
        assert_eq!(
            item.secondary.as_ref().map(|s| &s.action),
            Some(&connect_host_action("h", false))
        );
    }
}
