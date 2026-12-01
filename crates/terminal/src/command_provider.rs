// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Terminal-owned command metadata and executable contributions.

use std::rc::Rc;

use gpui::App;

use labonair_command_palette_core::{
    CommandContext, CommandDescriptor, CommandIcon, CommandId, CommandProvider, CommandSubmenu,
    PaletteAction, SubmenuAction, SubmenuDescriptor, SubmenuItem, SubmenuSecondary,
    SubmenuSnapshot,
};

/// Palette action owner name of the terminal capability.
pub const PALETTE_OWNER: &str = "terminal";

/// Row actions of the terminals page. The workspace executes them (it owns
/// tabs and the background-host handle); this crate owns the vocabulary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalPaletteAction {
    /// Reveal the tab of this window that shows the session.
    RevealTab(u64),
    /// Attach a background-host terminal as a new tab.
    OpenBackground(u64),
    /// Close a background-host terminal (its pane, else the session).
    KillBackground(u64),
}

impl TerminalPaletteAction {
    pub fn into_submenu(self) -> SubmenuAction {
        let (kind, id) = match self {
            Self::RevealTab(id) => ("reveal-tab", id),
            Self::OpenBackground(id) => ("open-background", id),
            Self::KillBackground(id) => ("kill-background", id),
        };
        SubmenuAction::Owner(PaletteAction::new(PALETTE_OWNER, kind).with_arg(id.to_string()))
    }

    pub fn decode(action: &PaletteAction) -> Option<Self> {
        if action.owner() != PALETTE_OWNER {
            return None;
        }
        let id = action.arg(0)?.parse().ok()?;
        Some(match action.kind() {
            "reveal-tab" => Self::RevealTab(id),
            "open-background" => Self::OpenBackground(id),
            "kill-background" => Self::KillBackground(id),
            _ => return None,
        })
    }
}
use labonair_command_palette_runtime::CommandHandlerRegistry;

use crate::command_ids;

/// The narrow workspace operation required by the terminal command surface.
///
/// The terminal module owns the command ID and its meaning; the workspace
/// supplies the active-pane target because it owns tab/pane orchestration.
pub trait TerminalCommandTarget {
    fn clear_active_terminal(&self, cx: &mut App);
    fn copy_selection(&self, cx: &mut App);
    fn paste(&self, cx: &mut App);
    fn scroll_to_top(&self, cx: &mut App);
    fn scroll_to_bottom(&self, cx: &mut App);
    fn reset(&self, cx: &mut App);
    fn scroll_page_up(&self, cx: &mut App);
    fn scroll_page_down(&self, cx: &mut App);
    fn scroll_line_up(&self, cx: &mut App);
    fn scroll_line_down(&self, cx: &mut App);
    /// Paste without bracketed-paste wrapping.
    fn paste_text(&self, cx: &mut App);
    fn rename(&self, window: &mut gpui::Window, cx: &mut App);
    /// Open every unclaimed session of the detached session host as a tab.
    fn recover_background_sessions(&self, window: &mut gpui::Window, cx: &mut App);
    /// Stop the detached session host with all its sessions, then quit.
    fn quit_and_stop_all_sessions(&self, cx: &mut App);
    /// Stop the detached session host (ending its sessions) and start a fresh one.
    fn restart_background_host(&self, cx: &mut App);
    /// End the focused hosted terminal's session (asks first when a
    /// foreground job runs). Reports a terminal that is not hosted.
    fn kill_session(&self, window: &mut gpui::Window, cx: &mut App);
    /// Close the focused hosted terminal's view but keep its session running
    /// (no confirmation). Reports a terminal that is not hosted.
    fn detach_session(&self, window: &mut gpui::Window, cx: &mut App);
    /// Make the focused hosted view the owner of PTY resize control.
    fn take_resize_control(&self, cx: &mut App);
    /// Reattach the focused hosted terminal to the background host.
    fn reconnect_to_host(&self, cx: &mut App);
    /// Report the background host state and session count.
    fn show_host_status(&self, cx: &mut App);
    /// Acknowledge every exited session of the background host.
    fn remove_exited_background_sessions(&self, cx: &mut App);
}

#[derive(Clone, Copy, Debug, Default)]
pub struct TerminalCommandProvider;

fn terminal_command(id: CommandId, title: &str, icon: CommandIcon) -> CommandDescriptor {
    CommandDescriptor::new(id, title, "Terminal")
        .with_contexts(&[CommandContext::Terminal, CommandContext::SshTerminal])
        .with_icon(icon)
}

impl CommandProvider for TerminalCommandProvider {
    fn commands(&self) -> Vec<CommandDescriptor> {
        vec![
            terminal_command(
                CommandId::ClearTerminal,
                "Clear Terminal",
                CommandIcon::Trash,
            )
            .with_search_terms(&["clear screen", "cls"]),
            terminal_command(
                CommandId::TerminalReset,
                "Reset Terminal",
                CommandIcon::Refresh,
            ),
            terminal_command(
                CommandId::TerminalCopySelection,
                "Copy Selection",
                CommandIcon::Copy,
            )
            .with_search_terms(&["copy terminal output", "copy text"]),
            terminal_command(CommandId::TerminalPaste, "Paste", CommandIcon::Download)
                .with_search_terms(&["paste from clipboard"]),
            terminal_command(
                CommandId::TerminalScrollToTop,
                "Scroll to Top",
                CommandIcon::PanelTop,
            ),
            terminal_command(
                CommandId::TerminalScrollToBottom,
                "Scroll to Bottom",
                CommandIcon::PanelBottom,
            ),
            terminal_command(
                CommandId::TerminalScrollPageUp,
                "Scroll Page Up",
                CommandIcon::PanelTop,
            ),
            terminal_command(
                CommandId::TerminalScrollPageDown,
                "Scroll Page Down",
                CommandIcon::PanelBottom,
            ),
            terminal_command(
                CommandId::TerminalScrollLineUp,
                "Scroll Line Up",
                CommandIcon::PanelTop,
            ),
            terminal_command(
                CommandId::TerminalScrollLineDown,
                "Scroll Line Down",
                CommandIcon::PanelBottom,
            ),
            terminal_command(
                CommandId::TerminalPasteText,
                "Paste Without Bracketed Paste",
                CommandIcon::Download,
            )
            .with_search_terms(&["plain paste", "paste text"]),
            terminal_command(
                CommandId::TerminalShowCharacterPalette,
                "Show Character Palette",
                CommandIcon::Terminal,
            )
            .with_search_terms(&["emoji", "symbols"]),
            terminal_command(
                CommandId::TerminalRename,
                "Rename Terminal",
                CommandIcon::Terminal,
            ),
            // Background host (K-03): one "Terminal: Background Host — …"
            // group, global (no terminal context) unless it targets the
            // focused terminal. Ids and bindings are unchanged.
            CommandDescriptor::new(
                CommandId::TerminalManage,
                "Terminal: See / Manage Terminals",
                "Terminal",
            )
            .with_search_terms(&[
                "background host",
                "background sessions",
                "terminal sessions",
            ])
            .with_icon(CommandIcon::Terminal)
            .with_submenu(CommandSubmenu::Terminals),
            CommandDescriptor::new(
                CommandId::TerminalRecoverBackgroundSessions,
                "Terminal: Background Host \u{2014} Open Orphaned Sessions",
                "Terminal",
            )
            .with_search_terms(&[
                "background host",
                "recover background sessions",
                "reattach terminal sessions",
                "reopen terminals",
            ])
            .with_icon(CommandIcon::Terminal),
            CommandDescriptor::new(
                command_ids::SHOW_HOST_STATUS,
                "Terminal: Background Host \u{2014} Show Status",
                "Terminal",
            )
            .with_search_terms(&["background host", "session host status", "daemon"])
            .with_icon(CommandIcon::Terminal),
            CommandDescriptor::new(
                command_ids::REMOVE_EXITED_BACKGROUND_SESSIONS,
                "Terminal: Background Host \u{2014} Remove Exited Sessions",
                "Terminal",
            )
            .with_search_terms(&["background host", "clean up", "acknowledge exited"])
            .with_icon(CommandIcon::Trash),
            CommandDescriptor::new(
                CommandId::TerminalRestartBackgroundHost,
                "Terminal: Background Host \u{2014} Restart",
                "Terminal",
            )
            .with_search_terms(&[
                "background host",
                "restart host",
                "restart session host",
                "terminal daemon",
            ])
            .with_icon(CommandIcon::Terminal),
            CommandDescriptor::new(
                CommandId::TerminalQuitAndStopAllSessions,
                "Terminal: Background Host \u{2014} Quit and Stop All Sessions",
                "Terminal",
            )
            .with_search_terms(&["background host", "quit and stop all sessions"])
            .with_icon(CommandIcon::Terminal),
            // Focused hosted terminal (the handler reports a plain terminal).
            terminal_command(
                command_ids::KILL_SESSION,
                "Terminal: Kill Session",
                CommandIcon::Close,
            )
            .with_search_terms(&["end session", "stop session", "background host"]),
            terminal_command(
                command_ids::DETACH,
                "Terminal: Detach (keep session running)",
                CommandIcon::Terminal,
            )
            .with_search_terms(&["background host", "keep session", "close view"]),
            terminal_command(
                command_ids::TAKE_RESIZE_CONTROL,
                "Terminal: Take Resize Control",
                CommandIcon::Terminal,
            )
            .with_search_terms(&[
                "shared terminal",
                "terminal size",
                "background host",
            ]),
            terminal_command(
                command_ids::RECONNECT_TO_HOST,
                "Terminal: Reconnect to Host",
                CommandIcon::Refresh,
            )
            .with_search_terms(&["reattach", "background host disconnected"]),
        ]
    }
}

/// Palette rows for the terminals of the background host. `tab` is the tab of
/// this window that shows the session, if any.
pub fn terminals_submenu(
    rows: impl IntoIterator<Item = (crate::BackgroundSession, Option<u64>)>,
) -> SubmenuSnapshot {
    SubmenuSnapshot {
        descriptor: SubmenuDescriptor::new("terminals", "Terminals", CommandSubmenu::Terminals)
            .with_icon(CommandIcon::Terminal)
            .with_empty_hint("No terminals in the background host"),
        items: rows
            .into_iter()
            .map(|(session, tab)| {
                let title = session
                    .label
                    .clone()
                    .or_else(|| session.title.clone())
                    .unwrap_or_else(|| format!("Terminal {}", session.id));
                let action = match tab {
                    Some(tab) => TerminalPaletteAction::RevealTab(tab),
                    None => TerminalPaletteAction::OpenBackground(session.id),
                };
                SubmenuItem::new(session.id.to_string(), title, action.into_submenu())
                    .with_subtitle(terminal_subtitle(&session, tab.is_some()))
                    .with_secondary(SubmenuSecondary {
                        label: "Close".to_string(),
                        action: TerminalPaletteAction::KillBackground(session.id).into_submenu(),
                    })
            })
            .collect(),
    }
}

/// `cwd · foreground job · state` of one background terminal.
fn terminal_subtitle(session: &crate::BackgroundSession, open_here: bool) -> String {
    let state = if session.exited {
        "exited"
    } else if open_here {
        if session.attached_count > 1 {
            "shared by multiple views"
        } else {
            "open in a tab"
        }
    } else if session.attached {
        if session.attached_count > 1 {
            "shared by multiple views"
        } else {
            "open in another window"
        }
    } else {
        // No tab of this window and nobody else attached: left behind.
        "orphaned (background)"
    };
    [
        session.cwd.as_deref(),
        session.foreground.as_deref(),
        Some(state),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" \u{b7} ")
}

/// Register executable handlers owned by the terminal capability.
pub fn register_handlers(
    registry: &mut CommandHandlerRegistry,
    target: Rc<dyn TerminalCommandTarget>,
) {
    macro_rules! register {
        ($id:expr, $method:ident) => {{
            let target = target.clone();
            registry
                .register($id, move |_window, cx| target.$method(cx))
                .expect("terminal command handler must have a unique id");
        }};
    }
    register!(CommandId::ClearTerminal, clear_active_terminal);
    register!(CommandId::TerminalReset, reset);
    register!(CommandId::TerminalCopySelection, copy_selection);
    register!(CommandId::TerminalPaste, paste);
    register!(CommandId::TerminalScrollToTop, scroll_to_top);
    register!(CommandId::TerminalScrollToBottom, scroll_to_bottom);
    register!(CommandId::TerminalScrollPageUp, scroll_page_up);
    register!(CommandId::TerminalScrollPageDown, scroll_page_down);
    register!(CommandId::TerminalScrollLineUp, scroll_line_up);
    register!(CommandId::TerminalScrollLineDown, scroll_line_down);
    register!(CommandId::TerminalPasteText, paste_text);
    registry
        .register(CommandId::TerminalShowCharacterPalette, |window, _cx| {
            window.show_character_palette()
        })
        .expect("terminal command handler must have a unique id");
    let recover_target = target.clone();
    registry
        .register(
            CommandId::TerminalRecoverBackgroundSessions,
            move |window, cx| recover_target.recover_background_sessions(window, cx),
        )
        .expect("terminal command handler must have a unique id");
    let quit_target = target.clone();
    registry
        .register(
            CommandId::TerminalQuitAndStopAllSessions,
            move |_window, cx| quit_target.quit_and_stop_all_sessions(cx),
        )
        .expect("terminal command handler must have a unique id");
    let restart_target = target.clone();
    registry
        .register(
            CommandId::TerminalRestartBackgroundHost,
            move |_window, cx| restart_target.restart_background_host(cx),
        )
        .expect("terminal command handler must have a unique id");
    let kill_target = target.clone();
    registry
        .register(command_ids::KILL_SESSION, move |window, cx| {
            kill_target.kill_session(window, cx)
        })
        .expect("terminal command handler must have a unique id");
    let detach_target = target.clone();
    registry
        .register(command_ids::DETACH, move |window, cx| {
            detach_target.detach_session(window, cx)
        })
        .expect("terminal command handler must have a unique id");
    register!(command_ids::TAKE_RESIZE_CONTROL, take_resize_control);
    register!(command_ids::RECONNECT_TO_HOST, reconnect_to_host);
    register!(command_ids::SHOW_HOST_STATUS, show_host_status);
    register!(
        command_ids::REMOVE_EXITED_BACKGROUND_SESSIONS,
        remove_exited_background_sessions
    );
    let rename_target = target.clone();
    registry
        .register(CommandId::TerminalRename, move |window, cx| {
            rename_target.rename(window, cx)
        })
        .expect("terminal command handler must have a unique id");
}

#[cfg(test)]
mod terminals_submenu_tests {
    use super::*;
    use crate::BackgroundSession;

    fn session(id: u64, attached: bool, exited: bool) -> BackgroundSession {
        BackgroundSession {
            id,
            pane_tag: None,
            persist_key: format!("persist-{id}"),
            label: Some("Ciel".to_string()),
            cwd: Some("/work/Ciel".to_string()),
            title: None,
            exited,
            attached,
            attached_count: u32::from(attached),
            foreground: Some("sleep".to_string()),
        }
    }

    #[test]
    fn open_here_switches_tab_and_detached_opens_a_tab() {
        let snapshot = terminals_submenu([
            (session(1, true, false), Some(7)),
            (session(2, false, false), None),
        ]);
        assert_eq!(
            snapshot.items[0].action,
            TerminalPaletteAction::RevealTab(7).into_submenu()
        );
        assert_eq!(
            snapshot.items[0].subtitle.as_deref(),
            Some("/work/Ciel \u{b7} sleep \u{b7} open in a tab")
        );
        assert_eq!(
            snapshot.items[1].action,
            TerminalPaletteAction::OpenBackground(2).into_submenu()
        );
        assert_eq!(
            snapshot.items[1].secondary.as_ref().map(|s| &s.action),
            Some(&TerminalPaletteAction::KillBackground(2).into_submenu())
        );
    }

    #[test]
    fn states_are_distinguishable() {
        let sub = |attached, exited, here| terminal_subtitle(&session(1, attached, exited), here);
        assert!(sub(false, true, false).ends_with("exited"));
        assert!(sub(true, false, false).ends_with("open in another window"));
        assert!(sub(false, false, false).ends_with("orphaned (background)"));
    }
}

#[cfg(test)]
mod command_surface_tests {
    use super::*;

    fn by_id(id: CommandId) -> CommandDescriptor {
        TerminalCommandProvider
            .commands()
            .into_iter()
            .find(|d| d.id == id)
            .expect("descriptor")
    }

    #[test]
    fn owner_ids_conform_and_are_registered() {
        for id in [
            command_ids::KILL_SESSION,
            command_ids::DETACH,
            command_ids::TAKE_RESIZE_CONTROL,
            command_ids::RECONNECT_TO_HOST,
            command_ids::SHOW_HOST_STATUS,
            command_ids::REMOVE_EXITED_BACKGROUND_SESSIONS,
        ] {
            let name = id.action_name();
            let (ns, action) = name.split_once("::").expect("namespace::Action");
            assert_eq!(ns, "terminal");
            assert!(action.starts_with(|c: char| c.is_ascii_uppercase()));
            assert!(action.chars().all(|c| c.is_ascii_alphanumeric()));
            assert_eq!(by_id(id).section, "Terminal");
        }
    }

    #[test]
    fn host_commands_form_one_titled_group_and_keep_their_ids() {
        for (id, name) in [
            (
                CommandId::TerminalRecoverBackgroundSessions,
                "terminal::RecoverBackgroundSessions",
            ),
            (
                CommandId::TerminalRestartBackgroundHost,
                "terminal::RestartBackgroundHost",
            ),
            (
                CommandId::TerminalQuitAndStopAllSessions,
                "terminal::QuitAndStopAllSessions",
            ),
            (CommandId::TerminalManage, "terminal::Manage"),
        ] {
            assert_eq!(id.action_name(), name);
            assert!(by_id(id).title.starts_with("Terminal: "), "{name}");
        }
        for id in [
            CommandId::TerminalRecoverBackgroundSessions,
            CommandId::TerminalRestartBackgroundHost,
            CommandId::TerminalQuitAndStopAllSessions,
            command_ids::SHOW_HOST_STATUS,
            command_ids::REMOVE_EXITED_BACKGROUND_SESSIONS,
        ] {
            assert!(by_id(id).title.starts_with("Terminal: Background Host"));
            assert!(by_id(id).contexts.is_empty(), "host commands are global");
        }
    }

    #[test]
    fn hosted_terminal_commands_need_a_terminal_context() {
        for id in [
            command_ids::KILL_SESSION,
            command_ids::DETACH,
            command_ids::TAKE_RESIZE_CONTROL,
            command_ids::RECONNECT_TO_HOST,
        ] {
            let d = by_id(id);
            assert!(d.is_available_in(Some(CommandContext::Terminal)));
            assert!(d.is_available_in(Some(CommandContext::SshTerminal)));
            assert!(!d.is_available_in(Some(CommandContext::Editor)));
            assert!(!d.is_available_in(None));
        }
    }
}
