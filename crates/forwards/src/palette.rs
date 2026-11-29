// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Palette contributions of the forwards owner (ADR 0016 §4): command
//! metadata, pure submenu builders, the query-aware second-step rows and the
//! typed decoding of palette actions into [`ForwardsUiEvent`]s. GPUI-free.

use labonair_command_palette_core::{
    CommandDescriptor, CommandIcon, CommandId, CommandProvider, CommandSubmenu, PaletteAction,
    SubmenuAction, SubmenuDescriptor, SubmenuItem, SubmenuSnapshot,
};
use labonair_ssh::{ForwardId, ForwardInfo};

use crate::{parse_quick, route_label, QuickSpec};

/// Typed request the forwards palette (and, later, the forwards UI) hands to
/// the workspace, which performs it through `SshForwardService`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ForwardsUiEvent {
    New {
        host_id: Option<String>,
        quick: Option<QuickSpec>,
    },
    Close(ForwardId),
    Restart(ForwardId),
    /// Start or stop a saved forward.
    Toggle(ForwardId),
    StopAll,
    Manage {
        host_id: Option<String>,
    },
    EditRoute {
        host_id: String,
    },
    /// Copy a forward's listen address to the clipboard.
    CopyAddress(String),
    /// Open a forward's address in the default browser.
    OpenInBrowser(String),
    /// Answer the pending prompt of an `AwaitingInput` forward.
    Prompt(ForwardId),
}

/// What a forwards/jump palette action asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ForwardsIntent {
    Ui(ForwardsUiEvent),
    /// Open SSH to `host_id` through a one-off route (outermost hop first).
    OpenSshVia {
        host_id: String,
        route: Vec<String>,
    },
}

/// Palette action owner name of the forwards / jump-route capability.
pub const PALETTE_OWNER: &str = "forwards";
const OPEN_EDITOR: &str = "open-editor";
const TOGGLE: &str = "toggle";
const CLOSE: &str = "close";
const EDIT_ROUTE: &str = "edit-route";
const OPEN_SSH_VIA: &str = "open-ssh-via";

fn owner_action(kind: &'static str) -> PaletteAction {
    PaletteAction::new(PALETTE_OWNER, kind)
}

/// Row action opening the forward editor, optionally for a host and with a
/// raw ssh quick spec (`-L 8080:db:5432`) the owner parses.
fn open_editor(host_id: &str, quick: Option<&str>) -> SubmenuAction {
    SubmenuAction::Owner(owner_action(OPEN_EDITOR).with_args(std::iter::once(host_id).chain(quick)))
}

/// Decodes a palette action owned by this module; `None` = not ours.
pub fn decode_action(action: &PaletteAction) -> Option<ForwardsIntent> {
    if action.owner() != PALETTE_OWNER {
        return None;
    }
    let first = || action.arg(0).map(str::to_string);
    Some(match action.kind() {
        OPEN_EDITOR => ForwardsIntent::Ui(ForwardsUiEvent::New {
            host_id: first(),
            quick: action.arg(1).and_then(|q| parse_quick(q).ok()),
        }),
        TOGGLE => ForwardsIntent::Ui(ForwardsUiEvent::Toggle(ForwardId(first()?))),
        CLOSE => ForwardsIntent::Ui(ForwardsUiEvent::Close(ForwardId(first()?))),
        EDIT_ROUTE => ForwardsIntent::Ui(ForwardsUiEvent::EditRoute { host_id: first()? }),
        OPEN_SSH_VIA => ForwardsIntent::OpenSshVia {
            host_id: first()?,
            route: action.args()[1..].to_vec(),
        },
        _ => return None,
    })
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

#[derive(Clone, Copy, Debug, Default)]
pub struct ForwardsCommandProvider;

impl CommandProvider for ForwardsCommandProvider {
    fn commands(&self) -> Vec<CommandDescriptor> {
        let c = |id, title, submenu: Option<CommandSubmenu>| {
            let d = CommandDescriptor::new(id, title, "Connections").with_icon(CommandIcon::Server);
            let d = match id {
                CommandId::ForwardsNew => {
                    d.with_search_terms(&["port forwarding", "ssh tunnel", "new tunnel"])
                }
                CommandId::ForwardsStartSaved => {
                    d.with_search_terms(&["saved tunnel", "start forwarding"])
                }
                CommandId::ForwardsStop => {
                    d.with_search_terms(&["active tunnel", "stop forwarding"])
                }
                CommandId::ForwardsStopAll => {
                    d.with_search_terms(&["close all tunnels", "stop forwarding"])
                }
                CommandId::ForwardsManage => {
                    d.with_search_terms(&["forwarding rules", "tunnel settings"])
                }
                CommandId::JumpEditRoute => {
                    d.with_search_terms(&["jump host", "ssh route", "proxy jump"])
                }
                CommandId::OpenSshVia => {
                    d.with_search_terms(&["proxy ssh", "connect through host"])
                }
                _ => d,
            };
            match submenu {
                Some(s) => d.with_submenu(s),
                None => d,
            }
        };
        vec![
            c(
                CommandId::ForwardsNew,
                "Port Forwards: New…",
                Some(CommandSubmenu::ForwardsHosts),
            ),
            c(
                CommandId::ForwardsStartSaved,
                "Port Forwards: Start Saved…",
                Some(CommandSubmenu::ForwardsSaved),
            ),
            c(
                CommandId::ForwardsStop,
                "Port Forwards: Stop…",
                Some(CommandSubmenu::ForwardsActive),
            ),
            c(CommandId::ForwardsStopAll, "Port Forwards: Stop All", None),
            c(CommandId::ForwardsManage, "Port Forwards: Manage", None),
            c(
                CommandId::JumpEditRoute,
                "Jump Hosts: Edit Route…",
                Some(CommandSubmenu::RouteHosts),
            ),
            c(
                CommandId::OpenSshVia,
                "Open SSH via…",
                Some(CommandSubmenu::ViaTargets),
            ),
        ]
    }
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
        carry: h.id.clone(),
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
        |h| SubmenuAction::Owner(owner_action(EDIT_ROUTE).with_arg(h.id.clone())),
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
                    SubmenuAction::Owner(owner_action(TOGGLE).with_arg(r.info.spec.id.0.clone())),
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
                    SubmenuAction::Owner(owner_action(CLOSE).with_arg(r.info.spec.id.0.clone())),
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
    carry: &str,
    query: &str,
    hosts: &[HostChoice],
) -> Vec<SubmenuItem> {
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
                    SubmenuAction::Owner(
                        owner_action(OPEN_SSH_VIA).with_args([carry, h.id.as_str()]),
                    ),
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

    fn decode(action: &SubmenuAction) -> Option<ForwardsIntent> {
        match action {
            SubmenuAction::Owner(action) => decode_action(action),
            _ => None,
        }
    }
    use labonair_ssh::{ForwardKind, ForwardLifetime, ForwardOrigin, ForwardSpec, ForwardState};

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
    fn provider_lists_the_seven_commands() {
        let cmds = ForwardsCommandProvider.commands();
        let titles: Vec<_> = cmds.iter().map(|c| c.title.as_str()).collect();
        assert_eq!(titles.len(), 7);
        assert!(titles.contains(&"Open SSH via…") && titles.contains(&"Port Forwards: Stop All"));
        assert!(cmds.iter().all(|c| c.section == "Connections"));
        assert!(cmds.iter().all(|c| c.default_bindings.is_empty()));
    }

    #[test]
    fn step_one_pickers_drill_or_act() {
        let new = forwards_hosts_submenu(&hosts());
        assert_eq!(
            new.items[1].action,
            SubmenuAction::Drill {
                submenu: CommandSubmenu::ForwardsQuick,
                carry: "b".into()
            }
        );
        assert_eq!(
            decode(&route_hosts_submenu(&hosts()).items[0].action),
            Some(ForwardsIntent::Ui(ForwardsUiEvent::EditRoute {
                host_id: "a".into()
            }))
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
            decode(&active.items[1].action),
            Some(ForwardsIntent::Ui(ForwardsUiEvent::Close(ForwardId(
                "p1".into()
            ))))
        );
    }

    #[test]
    fn quick_syntax_shows_parsed_row_after_host_pick() {
        let rows = dynamic_rows(
            CommandSubmenu::ForwardsQuick,
            "a",
            "-L 8080:db:5432",
            &hosts(),
        );
        assert_eq!(rows[0].title, "Forward -L 8080:db:5432 on A");
        let decoded = decode(&rows[0].action).unwrap();
        let ForwardsIntent::Ui(ForwardsUiEvent::New { host_id, quick }) = decoded else {
            panic!("expected New");
        };
        assert_eq!(host_id.as_deref(), Some("a"));
        assert_eq!(quick.unwrap().target_port, 5432);
        // Unparseable text only offers the editor row.
        let rows = dynamic_rows(CommandSubmenu::ForwardsQuick, "a", "-L nope", &hosts());
        assert_eq!(rows.len(), 1);
    }

    #[test]
    fn via_jumps_excludes_target_and_decodes_to_route() {
        let rows = dynamic_rows(CommandSubmenu::ViaJumps, "a", "", &hosts());
        assert_eq!(rows.len(), 1);
        assert_eq!(
            decode(&rows[0].action),
            Some(ForwardsIntent::OpenSshVia {
                host_id: "a".into(),
                route: vec!["b".into()]
            })
        );
        assert!(dynamic_rows(CommandSubmenu::ViaJumps, "a", "zzz", &hosts()).is_empty());
    }

    #[test]
    fn decode_ignores_foreign_actions() {
        assert_eq!(
            decode_action(&PaletteAction::new("tabs", "close").with_arg("f")),
            None
        );
        assert_eq!(
            decode_action(&PaletteAction::new(PALETTE_OWNER, CLOSE).with_arg("f")),
            Some(ForwardsIntent::Ui(ForwardsUiEvent::Close(ForwardId(
                "f".into()
            ))))
        );
        // A malformed payload (missing id) is rejected, not guessed.
        assert_eq!(
            decode_action(&PaletteAction::new(PALETTE_OWNER, CLOSE)),
            None
        );
    }
}
