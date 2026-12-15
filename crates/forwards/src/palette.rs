// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Palette contributions of the forwards owner (ADR 0009): command
//! metadata, pure submenu builders, the query-aware second-step rows and the
//! registered-command rows and multi-step host pickers. GPUI-free.

use labonair_command_palette_core::{
    CommandSubmenu, SubmenuAction, SubmenuDescriptor, SubmenuItem, SubmenuSnapshot,
};
use labonair_commands_core::{
    Access, ArgKind, ArgSemantics, ArgSpec, CommandDescriptor, CommandIcon, CommandId,
    ResultSchema, Scope,
};
use labonair_ssh::ForwardInfo;

use crate::{parse_quick, route_label};

/// Command that opens the editor for a new or saved forward.
pub const OPEN_EDITOR_COMMAND: CommandId = CommandId::new("forwards::OpenEditor");

fn host_arg(optional: bool) -> ArgSpec {
    let arg = if optional {
        ArgSpec::optional("host", ArgKind::String, "Saved SSH host id")
    } else {
        ArgSpec::required("host", ArgKind::String, "Saved SSH host id")
    };
    ArgSpec {
        semantics: ArgSemantics::HostId,
        ..arg
    }
}

fn forward_arg() -> ArgSpec {
    ArgSpec::required("forward", ArgKind::String, "Saved port-forward id")
}

fn command(
    id: labonair_commands_core::CommandId,
    title: &str,
    access: Access,
) -> CommandDescriptor {
    CommandDescriptor::new(id, title, "Connections")
        .with_icon(CommandIcon::Server)
        .with_access(access)
        .with_scope(Scope::App)
}

pub fn new_descriptor() -> CommandDescriptor {
    command(
        crate::command_ids::NEW,
        "Port Forwards: New…",
        Access::Execute,
    )
    .with_arg(host_arg(true))
    .with_arg(ArgSpec::optional(
        "quick",
        ArgKind::String,
        "SSH -L, -R or -D forward specification",
    ))
    .confirms()
    .without_palette_row()
    .with_result(ResultSchema::any())
}

pub fn toggle_descriptor() -> CommandDescriptor {
    command(
        crate::command_ids::TOGGLE,
        "Port Forwards: Toggle",
        Access::Change,
    )
    .with_arg(host_arg(false))
    .with_arg(forward_arg())
    .without_palette_row()
}

pub fn open_editor_command_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(OPEN_EDITOR_COMMAND, "Port Forwards: Edit", "Connections")
        .with_arg(ArgSpec {
            semantics: ArgSemantics::HostId,
            ..ArgSpec::optional("host", ArgKind::String, "Saved SSH host id")
        })
        .with_arg(ArgSpec::optional(
            "forward",
            ArgKind::String,
            "Saved port-forward id to edit; absent creates a forward",
        ))
        .with_arg(ArgSpec::optional(
            "quick",
            ArgKind::String,
            "SSH -L, -R or -D forward specification",
        ))
        .with_access(Access::Change)
        .with_scope(Scope::App)
        .without_palette_row()
}

pub fn start_descriptor() -> CommandDescriptor {
    command(
        crate::command_ids::START,
        "Port Forwards: Start",
        Access::Execute,
    )
    .with_arg(host_arg(false))
    .with_arg(forward_arg())
    .with_result(ResultSchema::object([("forward", ResultSchema::string())]))
    .without_palette_row()
}

pub fn start_saved_descriptor() -> CommandDescriptor {
    command(
        crate::command_ids::START_SAVED,
        "Port Forwards: Start Saved…",
        Access::Execute,
    )
    .with_arg(host_arg(true))
    .without_palette_row()
}

pub fn stop_descriptor() -> CommandDescriptor {
    command(
        crate::command_ids::STOP,
        "Port Forwards: Stop…",
        Access::Execute,
    )
    .with_arg(ArgSpec::optional(
        "forward",
        ArgKind::String,
        "Running port-forward id",
    ))
    .with_search_terms(&["active tunnel", "stop forwarding"])
    .with_icon(CommandIcon::Server)
    .without_palette_row()
}

pub fn manage_descriptor() -> CommandDescriptor {
    command(
        crate::command_ids::MANAGE,
        "Port Forwards: Manage",
        Access::Change,
    )
    .with_search_terms(&["forwarding rules", "tunnel settings"])
    .with_icon(CommandIcon::Server)
}

pub fn stop_all_descriptor() -> CommandDescriptor {
    command(
        crate::command_ids::STOP_ALL,
        "Port Forwards: Stop All",
        Access::Execute,
    )
}

pub fn delete_descriptor() -> CommandDescriptor {
    command(
        crate::command_ids::DELETE,
        "Port Forwards: Delete",
        Access::Destructive,
    )
    .with_arg(host_arg(false))
    .with_arg(forward_arg())
    .confirms()
    .without_palette_row()
}

pub fn open_in_browser_descriptor() -> CommandDescriptor {
    command(
        crate::command_ids::OPEN_IN_BROWSER,
        "Port Forwards: Open in Browser",
        Access::Change,
    )
    .with_arg(forward_arg())
    .without_palette_row()
}

pub fn copy_address_descriptor() -> CommandDescriptor {
    command(
        crate::command_ids::COPY_ADDRESS,
        "Port Forwards: Copy Address",
        Access::Change,
    )
    .with_arg(forward_arg())
    .without_palette_row()
}

pub fn edit_jump_route_descriptor() -> CommandDescriptor {
    command(
        crate::command_ids::EDIT_JUMP_ROUTE,
        "Jump Hosts: Edit Route…",
        Access::Change,
    )
    .with_arg(host_arg(true))
    .with_search_terms(&["jump host", "ssh route", "proxy jump"])
    .without_palette_row()
}

pub fn open_ssh_via_descriptor() -> CommandDescriptor {
    command(
        crate::command_ids::OPEN_SSH_VIA,
        "Open SSH via…",
        Access::Execute,
    )
    .with_arg(host_arg(true))
    .with_arg(ArgSpec {
        optional: true,
        ..ArgSpec::host_ids("route", "Jump-host ids, outermost hop first")
    })
    .with_search_terms(&["proxy ssh", "connect through host"])
    .without_palette_row()
}

pub fn execution_descriptors() -> Vec<CommandDescriptor> {
    vec![
        new_descriptor(),
        toggle_descriptor(),
        start_descriptor(),
        start_saved_descriptor(),
        stop_descriptor(),
        stop_all_descriptor(),
        manage_descriptor(),
        delete_descriptor(),
        open_in_browser_descriptor(),
        copy_address_descriptor(),
        edit_jump_route_descriptor(),
        open_ssh_via_descriptor(),
    ]
}

/// Row action opening the forward editor, optionally for a host and with a
/// raw ssh quick spec (`-L 8080:db:5432`) the owner parses.
fn open_editor(host_id: &str, quick: Option<&str>) -> SubmenuAction {
    let mut args = serde_json::json!({"host": host_id});
    if let Some(quick) = quick {
        args["quick"] = serde_json::Value::String(quick.to_owned());
    }
    SubmenuAction::Run {
        id: crate::command_ids::NEW,
        args,
        target: labonair_commands_core::CommandTarget::default(),
    }
}

/// A host the user can pick (mirrors the Hosts picker row without depending
/// on the Hosts crate).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostChoice {
    pub id: String,
    pub name: String,
    pub subtitle: String,
}

/// A forward plus the display name of its host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForwardRow {
    pub info: ForwardInfo,
    pub host_name: String,
}

fn host_picker(
    id: &str,
    title: &str,
    submenu: CommandSubmenu,
    hosts: &[HostChoice],
    action: impl Fn(&HostChoice) -> SubmenuAction,
) -> SubmenuSnapshot {
    SubmenuSnapshot {
        descriptor: page(
            id,
            title,
            submenu,
            "Search hosts\u{2026}",
            "No hosts configured yet",
        ),
        items: hosts
            .iter()
            .map(|h| {
                SubmenuItem::new(h.id.clone(), h.name.clone(), action(h))
                    .with_subtitle(h.subtitle.clone())
            })
            .collect(),
    }
}

fn page(
    id: &str,
    title: &str,
    submenu: CommandSubmenu,
    placeholder: &str,
    empty_hint: &str,
) -> SubmenuDescriptor {
    SubmenuDescriptor::new(id, title, submenu)
        .with_icon(CommandIcon::Server)
        .with_placeholder(placeholder)
        .with_empty_hint(empty_hint)
}

/// Descriptor-only page of the second `Port Forwards: New…` step; its rows come
/// from [`dynamic_rows`].
pub fn forwards_quick_submenu() -> SubmenuSnapshot {
    SubmenuSnapshot {
        descriptor: page(
            "forwards-quick",
            "Forward",
            CommandSubmenu::ForwardsQuick,
            "Type -L, -R or -D spec, e.g. -L 8080:db:5432\u{2026}",
            "Type a spec such as -L 8080:db:5432",
        ),
        items: Vec::new(),
    }
}

/// Descriptor-only page of the second `Open SSH via…` step; its rows come from
/// [`dynamic_rows`].
pub fn via_jumps_submenu() -> SubmenuSnapshot {
    SubmenuSnapshot {
        descriptor: page(
            "via-jumps",
            "Via",
            CommandSubmenu::ViaJumps,
            "Search hosts\u{2026}",
            "No other hosts to jump through",
        ),
        items: Vec::new(),
    }
}

fn drill(submenu: CommandSubmenu, h: &HostChoice) -> SubmenuAction {
    SubmenuAction::Drill {
        submenu,
        carry: vec![h.id.clone()],
    }
}

/// Step 1 of `Port Forwards: New…` (host first, then the spec step).
pub fn forwards_hosts_submenu(hosts: &[HostChoice]) -> SubmenuSnapshot {
    host_picker(
        "forwards-hosts",
        "New Port Forward",
        CommandSubmenu::ForwardsHosts,
        hosts,
        |h| drill(CommandSubmenu::ForwardsQuick, h),
    )
}

/// `Jump Hosts: Edit Route…`.
pub fn route_hosts_submenu(hosts: &[HostChoice]) -> SubmenuSnapshot {
    host_picker(
        "route-hosts",
        "Jump Route",
        CommandSubmenu::RouteHosts,
        hosts,
        |h| SubmenuAction::Run {
            id: crate::command_ids::EDIT_JUMP_ROUTE,
            args: serde_json::json!({"host": h.id}),
            target: labonair_commands_core::CommandTarget::default(),
        },
    )
}

/// Step 1 of `Open SSH via…` (target host).
pub fn via_targets_submenu(hosts: &[HostChoice]) -> SubmenuSnapshot {
    host_picker(
        "via-targets",
        "Open SSH via",
        CommandSubmenu::ViaTargets,
        hosts,
        |h| drill(CommandSubmenu::ViaJumps, h),
    )
}

fn forward_item(row: &ForwardRow, action: SubmenuAction) -> SubmenuItem {
    let spec = &row.info.spec;
    SubmenuItem::new(
        spec.id.0.clone(),
        spec.name
            .clone()
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| route_label(spec)),
        action,
    )
    .with_subtitle(format!("{} · {}", row.host_name, route_label(spec)))
    .active(row.info.is_running())
}

/// `Port Forwards: Start Saved…` — saved forwards; `active` = running.
pub fn saved_forwards_submenu(rows: &[ForwardRow]) -> SubmenuSnapshot {
    SubmenuSnapshot {
        descriptor: page(
            "forwards-saved",
            "Saved Port Forwards",
            CommandSubmenu::ForwardsSaved,
            "Search port forwards\u{2026}",
            "No saved port forwards",
        ),
        items: rows
            .iter()
            .filter(|r| r.info.saved)
            .map(|r| {
                forward_item(
                    r,
                    SubmenuAction::Run {
                        id: crate::command_ids::TOGGLE,
                        args: serde_json::json!({
                            "host": r.info.spec.host_id,
                            "forward": r.info.spec.id.0,
                        }),
                        target: labonair_commands_core::CommandTarget::default(),
                    },
                )
            })
            .collect(),
    }
}

/// `Port Forwards: Stop…` — running forwards only.
pub fn active_forwards_submenu(rows: &[ForwardRow]) -> SubmenuSnapshot {
    SubmenuSnapshot {
        descriptor: page(
            "forwards-active",
            "Active Port Forwards",
            CommandSubmenu::ForwardsActive,
            "Search port forwards\u{2026}",
            "No active port forwards",
        ),
        items: rows
            .iter()
            .filter(|r| r.info.is_running())
            .map(|r| {
                forward_item(
                    r,
                    SubmenuAction::Run {
                        id: crate::command_ids::STOP,
                        args: serde_json::json!({"forward": r.info.spec.id.0}),
                        target: labonair_commands_core::CommandTarget::default(),
                    },
                )
            })
            .collect(),
    }
}

fn matches_query(h: &HostChoice, query: &str) -> bool {
    let q = query.trim().to_lowercase();
    q.is_empty() || h.name.to_lowercase().contains(&q) || h.subtitle.to_lowercase().contains(&q)
}

/// Query-aware rows of the second step. `carry` is the host picked in step 1.
/// - `ForwardsQuick`: the parsed quick spec row (`Forward -L 8080:db:5432 on
///   <host>`) when the query parses, then an editor row.
/// - `ViaJumps`: every other host as the jump (single hop; the data type is a
///   route so more hops can be added later).
pub fn dynamic_rows(
    submenu: CommandSubmenu,
    carry: &[String],
    query: &str,
    hosts: &[HostChoice],
) -> Vec<SubmenuItem> {
    let carry = carry.first().map(String::as_str).unwrap_or_default();
    let host_name = hosts
        .iter()
        .find(|h| h.id == carry)
        .map_or(carry, |h| h.name.as_str());
    match submenu {
        CommandSubmenu::ForwardsQuick => {
            let mut rows = Vec::new();
            let query = query.trim();
            if !query.is_empty() && parse_quick(query).is_ok() {
                rows.push(SubmenuItem::new(
                    "quick",
                    format!("Forward {query} on {host_name}"),
                    open_editor(carry, Some(query)),
                ));
            }
            rows.push(
                SubmenuItem::new(
                    "editor",
                    format!("Custom forward on {host_name}…"),
                    open_editor(carry, None),
                )
                .with_subtitle("Type -L, -R or -D to use the ssh quick syntax"),
            );
            rows
        }
        CommandSubmenu::ViaJumps => hosts
            .iter()
            .filter(|h| h.id != carry && matches_query(h, query))
            .map(|h| {
                SubmenuItem::new(
                    h.id.clone(),
                    format!("{host_name} via {}", h.name),
                    SubmenuAction::Run {
                        id: crate::command_ids::OPEN_SSH_VIA,
                        args: serde_json::json!({"host": carry, "route": [h.id]}),
                        target: labonair_commands_core::CommandTarget::default(),
                    },
                )
                .with_subtitle(h.subtitle.clone())
            })
            .collect(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use labonair_ssh::{
        ForwardId, ForwardKind, ForwardLifetime, ForwardOrigin, ForwardSpec, ForwardState,
    };

    fn hosts() -> Vec<HostChoice> {
        ["a", "b"]
            .iter()
            .map(|id| HostChoice {
                id: id.to_string(),
                name: id.to_uppercase(),
                subtitle: format!("u@{id}:22"),
            })
            .collect()
    }

    fn row(id: &str, state: ForwardState, saved: bool) -> ForwardRow {
        ForwardRow {
            host_name: "A".into(),
            info: ForwardInfo {
                spec: ForwardSpec {
                    id: ForwardId(id.into()),
                    host_id: "a".into(),
                    kind: ForwardKind::Local,
                    name: None,
                    listen_host: "127.0.0.1".into(),
                    listen_port: 8080,
                    target_host: "db".into(),
                    target_port: 5432,
                },
                state,
                lifetime: ForwardLifetime::Pinned,
                origin: ForwardOrigin::App,
                bound_port: None,
                connections: 0,
                bytes_in: 0,
                bytes_out: 0,
                saved,
            },
        }
    }

    #[test]
    fn picker_commands_are_hidden_from_static_palette_rows() {
        let commands = [
            new_descriptor(),
            start_saved_descriptor(),
            stop_descriptor(),
            edit_jump_route_descriptor(),
            open_ssh_via_descriptor(),
        ];
        assert!(commands.iter().all(|command| command.palette_hidden));
        let via = open_ssh_via_descriptor();
        assert_eq!(
            via.args
                .iter()
                .find(|arg| arg.name == "host")
                .unwrap()
                .semantics,
            ArgSemantics::HostId
        );
        assert_eq!(
            via.args
                .iter()
                .find(|arg| arg.name == "route")
                .unwrap()
                .semantics,
            ArgSemantics::HostIds
        );
    }

    #[test]
    fn step_one_pickers_drill_or_act() {
        let new = forwards_hosts_submenu(&hosts());
        assert_eq!(
            new.items[1].action,
            SubmenuAction::Drill {
                submenu: CommandSubmenu::ForwardsQuick,
                carry: vec!["b".into()]
            }
        );
        assert_eq!(
            route_hosts_submenu(&hosts()).items[0].action,
            SubmenuAction::Run {
                id: crate::command_ids::EDIT_JUMP_ROUTE,
                args: serde_json::json!({"host": "a"}),
                target: labonair_commands_core::CommandTarget::default(),
            }
        );
    }

    #[test]
    fn saved_and_active_submenus_filter_and_mark_running() {
        let rows = [
            row("s1", ForwardState::Active, true),
            row("s2", ForwardState::Stopped, true),
            row("p1", ForwardState::Active, false),
        ];
        let saved = saved_forwards_submenu(&rows);
        assert_eq!(saved.items.len(), 2);
        assert!(saved.items[0].active && !saved.items[1].active);
        assert_eq!(
            saved.items[0].subtitle.as_deref(),
            Some("A · 127.0.0.1:8080 → db:5432")
        );
        let active = active_forwards_submenu(&rows);
        assert_eq!(active.items.len(), 2);
        assert_eq!(
            active.items[1].action,
            SubmenuAction::Run {
                id: crate::command_ids::STOP,
                args: serde_json::json!({"forward": "p1"}),
                target: labonair_commands_core::CommandTarget::default(),
            }
        );
    }

    #[test]
    fn quick_syntax_shows_parsed_row_after_host_pick() {
        let rows = dynamic_rows(
            CommandSubmenu::ForwardsQuick,
            &["a".into()],
            "-L 8080:db:5432",
            &hosts(),
        );
        assert_eq!(rows[0].title, "Forward -L 8080:db:5432 on A");
        assert_eq!(
            rows[0].action,
            SubmenuAction::Run {
                id: crate::command_ids::NEW,
                args: serde_json::json!({"host": "a", "quick": "-L 8080:db:5432"}),
                target: labonair_commands_core::CommandTarget::default(),
            }
        );
        // Unparseable text only offers the editor row.
        let rows = dynamic_rows(
            CommandSubmenu::ForwardsQuick,
            &["a".into()],
            "-L nope",
            &hosts(),
        );
        assert_eq!(rows.len(), 1);
    }

    #[test]
    fn via_jumps_excludes_target_and_runs_open_ssh_command() {
        let rows = dynamic_rows(CommandSubmenu::ViaJumps, &["a".into()], "", &hosts());
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].action,
            SubmenuAction::Run {
                id: crate::command_ids::OPEN_SSH_VIA,
                args: serde_json::json!({"host": "a", "route": ["b"]}),
                target: labonair_commands_core::CommandTarget::default(),
            }
        );
        assert!(dynamic_rows(CommandSubmenu::ViaJumps, &["a".into()], "zzz", &hosts()).is_empty());
    }
}
