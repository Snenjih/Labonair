// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Hosts-owned command metadata.

use crate::HostPickerRow;

use labonair_command_palette_core::{
    ArgKind, ArgSpec, CommandDescriptor, CommandIcon, CommandId, CommandProvider, CommandSubmenu,
    PaletteAction, SubmenuAction, SubmenuDescriptor, SubmenuItem, SubmenuSecondary,
    SubmenuSnapshot,
};

/// Palette action owner name of the hosts capability.
pub const PALETTE_OWNER: &str = "hosts";
const CONNECT_HOST: &str = "connect-host";

/// Row action opening `host_id` over SFTP (`sftp`) or SSH.
pub fn connect_host_action(host_id: &str, sftp: bool) -> SubmenuAction {
    SubmenuAction::Owner(
        PaletteAction::new(PALETTE_OWNER, CONNECT_HOST)
            .with_args([host_id, if sftp { "sftp" } else { "ssh" }]),
    )
}

/// Decode a [`connect_host_action`] into `(host_id, sftp)`.
pub fn decode_connect_host(action: &PaletteAction) -> Option<(&str, bool)> {
    if !action.is(PALETTE_OWNER, CONNECT_HOST) {
        return None;
    }
    Some((action.arg(0)?, action.arg(1)? == "sftp"))
}

#[derive(Clone, Copy, Debug, Default)]
pub struct HostsCommandProvider;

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
    ArgSpec::optional(
        "host",
        ArgKind::String,
        "Saved host id; absent opens the host picker",
    )
}

impl CommandProvider for HostsCommandProvider {
    fn commands(&self) -> Vec<CommandDescriptor> {
        vec![
            CommandDescriptor::new(CommandId::OpenHosts, "Open Hosts", "Connections")
                .with_search_terms(&["servers", "ssh connections", "remote hosts"])
                .with_icon(CommandIcon::Server)
                .with_submenu(CommandSubmenu::Hosts),
            CommandDescriptor::new(CommandId::NewSshTab, "New SSH Tab", "Connections")
                .with_arg(host_arg())
                .with_search_terms(&["connect ssh", "remote terminal"])
                .with_icon(CommandIcon::Terminal)
                .with_submenu(CommandSubmenu::Hosts),
            CommandDescriptor::new(CommandId::NewSftpTab, "New SFTP Tab", "Connections")
                .with_arg(host_arg())
                .with_search_terms(&["sftp files", "remote file browser"])
                .with_icon(CommandIcon::Folder)
                .with_submenu(CommandSubmenu::SftpHosts),
        ]
    }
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
