// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Terminal-owned command metadata and executable contributions.

use std::rc::Rc;

use gpui::{App, AppContext, Task, Window};
use serde_json::Value;

use labonair_commands::{
    decision_channel, CommandServices, Commands, ConfirmationPrompt, DecisionReceiver,
    DecisionSender, Handler,
};

use labonair_command_palette_core::{
    CommandSubmenu, SubmenuAction, SubmenuDescriptor, SubmenuItem, SubmenuSecondary,
    SubmenuSnapshot,
};
use labonair_commands_core::{
    Access, Actor, ArgKind, ArgSpec, CommandContext, CommandDescriptor, CommandError, CommandIcon,
    CommandId, CommandRegistryError, CommandResult, CommandTarget, Decision, ResultSchema, Scope,
};

/// Row actions of the terminals page. The workspace executes them (it owns
/// tabs and the background-host handle); this crate owns the vocabulary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminalSubmenuAction {
    /// Reveal the tab of this window that shows the session.
    RevealTab(String),
    /// Attach a background-host terminal as a new tab.
    OpenBackground(u64),
    /// Close a background-host terminal (its pane, else the session).
    KillBackground(u64),
}

impl TerminalSubmenuAction {
    pub fn into_submenu(self) -> SubmenuAction {
        match self {
            Self::RevealTab(tab) => SubmenuAction::Run {
                id: CommandId::new("tab::Focus"),
                args: Value::Null,
                target: CommandTarget {
                    tab: Some(tab),
                    ..CommandTarget::default()
                },
            },
            Self::OpenBackground(session) => SubmenuAction::Run {
                id: command_ids::OPEN_BACKGROUND_SESSION,
                args: serde_json::json!({"session": session}),
                target: labonair_commands_core::CommandTarget::default(),
            },
            Self::KillBackground(session) => SubmenuAction::Run {
                id: command_ids::KILL_BACKGROUND_SESSION,
                args: serde_json::json!({"session": session}),
                target: labonair_commands_core::CommandTarget::default(),
            },
        }
    }
}
use crate::command_ids;

/// Workspace operations used by terminal commands.
///
/// Pane methods receive the public id resolved by the command dispatcher.
pub trait TerminalHost {
    fn clear_terminal(&self, pane: &str, cx: &mut App) -> CommandResult;
    fn copy_selection(&self, pane: &str, cx: &mut App) -> CommandResult;
    fn paste(&self, pane: &str, cx: &mut App) -> CommandResult;
    fn scroll_to_top(&self, pane: &str, cx: &mut App) -> CommandResult;
    fn scroll_to_bottom(&self, pane: &str, cx: &mut App) -> CommandResult;
    fn reset(&self, pane: &str, cx: &mut App) -> CommandResult;
    fn scroll_page_up(&self, pane: &str, cx: &mut App) -> CommandResult;
    fn scroll_page_down(&self, pane: &str, cx: &mut App) -> CommandResult;
    fn scroll_line_up(&self, pane: &str, cx: &mut App) -> CommandResult;
    fn scroll_line_down(&self, pane: &str, cx: &mut App) -> CommandResult;
    fn paste_text(&self, pane: &str, cx: &mut App) -> CommandResult;
    fn rename(&self, pane: &str, window: &mut Window, cx: &mut App) -> CommandResult;
    fn restart_shell(&self, pane: &str, window: &mut Window, cx: &mut App) -> CommandResult;
    fn take_resize_control(&self, pane: &str, cx: &mut App) -> CommandResult;
    fn reconnect_to_host(&self, pane: &str, cx: &mut App) -> CommandResult;
    fn start_host_new_shell(&self, pane: &str, window: &mut Window, cx: &mut App) -> CommandResult;
    fn kill_session(
        &self,
        pane: &str,
        actor: Actor,
        force: bool,
        reply: DecisionSender,
        window: &mut Window,
        cx: &mut App,
    ) -> CommandResult;
}

pub trait TerminalAppHost {
    fn restart_confirmation_prompt(&self, _: &App) -> ConfirmationPrompt {
        ConfirmationPrompt::new(
            "Restart background host?",
            "Restarting ends every session in all app windows and instances connected to this host.",
            "Restart host",
        )
    }
    fn quit_confirmation_prompt(&self, _: &App) -> ConfirmationPrompt {
        ConfirmationPrompt::new(
            "Quit and stop all sessions?",
            "Quitting stops every background session and exits Labonair.",
            "Quit and stop all",
        )
    }
    /// Stop the detached session host with all its sessions, then quit.
    fn quit_and_stop_all_sessions(
        &self,
        actor: Actor,
        force: bool,
        reply: DecisionSender,
        cx: &mut App,
    ) -> CommandResult;
    /// Stop the detached session host (ending its sessions) and start a fresh one.
    fn restart_background_host(
        &self,
        actor: Actor,
        force: bool,
        cx: &mut App,
    ) -> Task<CommandResult>;
    /// Start the background host if none runs.
    fn start_background_host(&self, cx: &mut App);
    /// Report the background host state and session count.
    fn show_host_status(&self, cx: &mut App);
    /// Open the background host's log file.
    fn show_host_log(&self, window: &mut gpui::Window, cx: &mut App) -> CommandResult;
    /// Acknowledge every exited session of the background host.
    fn remove_exited_background_sessions(&self, cx: &mut App);
    fn open_background_session(
        &self,
        session: u64,
        window: &mut Window,
        cx: &mut App,
    ) -> Task<CommandResult>;
    fn kill_background_session(
        &self,
        session: u64,
        actor: Actor,
        force: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> Task<CommandResult>;
    fn list_resume_reports(&self, cx: &mut App) -> Task<Result<Vec<ResumeReportRecord>, String>>;
    fn clear_resume_report(
        &self,
        session: u64,
        owner_pid: u32,
        cx: &mut App,
    ) -> Task<Result<(), String>>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResumeReportRecord {
    pub session: u64,
    pub pane: Option<String>,
    pub report: crate::resume_protocol::ResumeReport,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct TerminalCommandProvider;

fn terminal_command(id: CommandId, title: &str, icon: CommandIcon) -> CommandDescriptor {
    CommandDescriptor::new(id, title, "Terminal")
        .with_contexts(&[CommandContext::Terminal, CommandContext::SshTerminal])
        .with_icon(icon)
}

fn pane_command(
    id: CommandId,
    title: &str,
    icon: CommandIcon,
    access: Access,
) -> CommandDescriptor {
    terminal_command(id, title, icon)
        .with_access(access)
        .with_scope(Scope::Terminal)
        .with_result(ResultSchema::none())
}

#[derive(Clone, Copy)]
enum TerminalPaneCommand {
    Clear,
    Reset,
    Copy,
    Paste,
    ScrollToTop,
    ScrollToBottom,
    ScrollPageUp,
    ScrollPageDown,
    ScrollLineUp,
    ScrollLineDown,
    PasteText,
    ShowCharacterPalette,
    Rename,
    RestartShell,
    TakeResizeControl,
    ReconnectToHost,
    StartHostNewShell,
    KillSession,
}

fn pane_commands() -> Vec<(CommandDescriptor, TerminalPaneCommand)> {
    vec![
        (
            pane_command(
                command_ids::CLEAR,
                "Clear Terminal",
                CommandIcon::Trash,
                Access::Change,
            )
            .with_search_terms(&["clear screen", "cls"]),
            TerminalPaneCommand::Clear,
        ),
        (
            pane_command(
                command_ids::RESET,
                "Reset Terminal",
                CommandIcon::Refresh,
                Access::Change,
            ),
            TerminalPaneCommand::Reset,
        ),
        (
            pane_command(
                command_ids::COPY,
                "Copy Selection",
                CommandIcon::Copy,
                Access::Change,
            )
            .with_search_terms(&["copy terminal output", "copy text"]),
            TerminalPaneCommand::Copy,
        ),
        (
            pane_command(
                command_ids::PASTE,
                "Paste",
                CommandIcon::Download,
                Access::Change,
            )
            .with_search_terms(&["paste from clipboard"]),
            TerminalPaneCommand::Paste,
        ),
        (
            pane_command(
                command_ids::SCROLL_TO_TOP,
                "Scroll to Top",
                CommandIcon::PanelTop,
                Access::Change,
            ),
            TerminalPaneCommand::ScrollToTop,
        ),
        (
            pane_command(
                command_ids::SCROLL_TO_BOTTOM,
                "Scroll to Bottom",
                CommandIcon::PanelBottom,
                Access::Change,
            ),
            TerminalPaneCommand::ScrollToBottom,
        ),
        (
            pane_command(
                command_ids::SCROLL_PAGE_UP,
                "Scroll Page Up",
                CommandIcon::PanelTop,
                Access::Change,
            ),
            TerminalPaneCommand::ScrollPageUp,
        ),
        (
            pane_command(
                command_ids::SCROLL_PAGE_DOWN,
                "Scroll Page Down",
                CommandIcon::PanelBottom,
                Access::Change,
            ),
            TerminalPaneCommand::ScrollPageDown,
        ),
        (
            pane_command(
                command_ids::SCROLL_LINE_UP,
                "Scroll Line Up",
                CommandIcon::PanelTop,
                Access::Change,
            ),
            TerminalPaneCommand::ScrollLineUp,
        ),
        (
            pane_command(
                command_ids::SCROLL_LINE_DOWN,
                "Scroll Line Down",
                CommandIcon::PanelBottom,
                Access::Change,
            ),
            TerminalPaneCommand::ScrollLineDown,
        ),
        (
            pane_command(
                command_ids::PASTE_TEXT,
                "Paste Without Bracketed Paste",
                CommandIcon::Download,
                Access::Change,
            )
            .with_search_terms(&["plain paste", "paste text"]),
            TerminalPaneCommand::PasteText,
        ),
        (
            pane_command(
                command_ids::SHOW_CHARACTER_PALETTE,
                "Show Character Palette",
                CommandIcon::Terminal,
                Access::Change,
            )
            .with_search_terms(&["emoji", "symbols"]),
            TerminalPaneCommand::ShowCharacterPalette,
        ),
        (
            pane_command(
                command_ids::RENAME,
                "Rename Terminal",
                CommandIcon::Terminal,
                Access::Change,
            ),
            TerminalPaneCommand::Rename,
        ),
        (
            pane_command(
                command_ids::RESTART_SHELL,
                "Restart Terminal Shell",
                CommandIcon::Refresh,
                Access::Change,
            ),
            TerminalPaneCommand::RestartShell,
        ),
        (
            pane_command(
                command_ids::TAKE_RESIZE_CONTROL,
                "Terminal: Take Resize Control",
                CommandIcon::Terminal,
                Access::Change,
            )
            .with_search_terms(&[
                "shared terminal",
                "terminal size",
                "background host",
            ]),
            TerminalPaneCommand::TakeResizeControl,
        ),
        (
            pane_command(
                command_ids::RECONNECT_TO_HOST,
                "Terminal: Reconnect to Host",
                CommandIcon::Refresh,
                Access::Change,
            )
            .with_search_terms(&["reattach", "background host disconnected"]),
            TerminalPaneCommand::ReconnectToHost,
        ),
        (
            pane_command(
                command_ids::START_HOST_NEW_SHELL,
                "Terminal: Start Host and New Shell Here",
                CommandIcon::Refresh,
                Access::Change,
            )
            .with_search_terms(&["session lost", "background host stopped"]),
            TerminalPaneCommand::StartHostNewShell,
        ),
        (
            pane_command(
                command_ids::KILL_SESSION,
                "Terminal: Kill Session",
                CommandIcon::Close,
                Access::Destructive,
            )
            .with_search_terms(&["end session", "stop session", "background host"])
            .confirms(),
            TerminalPaneCommand::KillSession,
        ),
    ]
}

#[derive(Clone, Copy)]
enum TerminalAppCommand {
    ShowHostLog,
    ShowHostStatus,
    StartHost,
    RemoveExitedBackgroundSessions,
    RestartBackgroundHost,
    QuitAndStopAllSessions,
    OpenBackgroundSession,
    KillBackgroundSession,
    ListResumeReports,
    ClearResumeReport,
}

fn host_command(id: CommandId, title: &str, access: Access, confirms: bool) -> CommandDescriptor {
    let descriptor = CommandDescriptor::new(id, title, "Terminal")
        .with_scope(Scope::App)
        .with_access(access)
        .with_icon(if id == command_ids::REMOVE_EXITED_BACKGROUND_SESSIONS {
            CommandIcon::Trash
        } else {
            CommandIcon::Terminal
        })
        .with_result(ResultSchema::none());
    if confirms {
        descriptor.confirms()
    } else {
        descriptor
    }
}

fn app_commands() -> Vec<(CommandDescriptor, TerminalAppCommand)> {
    let opened_session_result = ResultSchema::object([
        ("space", ResultSchema::any()),
        ("tab", ResultSchema::string()),
        ("pane", ResultSchema::string()),
    ]);
    vec![
        (
            CommandDescriptor::new(
                command_ids::LIST_RESUME_REPORTS,
                "Terminal: List Resume Reports",
                "Terminal",
            )
            .without_palette_row()
            .with_scope(Scope::App)
            .with_access(Access::Read)
            .with_result(ResultSchema::array(ResultSchema::object([
                ("session", ResultSchema::integer()),
                ("pane", ResultSchema::nullable_string()),
                ("ownerPid", ResultSchema::integer()),
                ("program", ResultSchema::string()),
                ("cwd", ResultSchema::nullable_string()),
                ("time", ResultSchema::integer()),
                ("trusted", ResultSchema::boolean()),
                ("reason", ResultSchema::string()),
            ]))),
            TerminalAppCommand::ListResumeReports,
        ),
        (
            CommandDescriptor::new(
                command_ids::CLEAR_RESUME_REPORT,
                "Terminal: Clear Resume Report",
                "Terminal",
            )
            .without_palette_row()
            .with_scope(Scope::App)
            .with_access(Access::Destructive)
            .with_result(ResultSchema::object([("cleared", ResultSchema::boolean())]))
            .with_arg(ArgSpec::required(
                "session",
                ArgKind::Integer,
                "Background session id",
            ))
            .with_arg(ArgSpec::required(
                "ownerPid",
                ArgKind::Integer,
                "Resume report owner process id",
            )),
            TerminalAppCommand::ClearResumeReport,
        ),
        (
            host_command(
                command_ids::SHOW_HOST_LOG,
                "Terminal: Background Host — Show Log",
                Access::Change,
                false,
            )
            .with_search_terms(&["host.log", "daemon log"]),
            TerminalAppCommand::ShowHostLog,
        ),
        (
            host_command(
                command_ids::SHOW_HOST_STATUS,
                "Terminal: Background Host — Show Status",
                Access::Read,
                false,
            )
            .with_search_terms(&["background host", "session host status", "daemon"]),
            TerminalAppCommand::ShowHostStatus,
        ),
        (
            host_command(
                command_ids::START_HOST,
                "Terminal: Background Host — Start",
                Access::Change,
                false,
            )
            .with_search_terms(&["background host", "start session host", "daemon"]),
            TerminalAppCommand::StartHost,
        ),
        (
            host_command(
                command_ids::REMOVE_EXITED_BACKGROUND_SESSIONS,
                "Terminal: Background Host — Remove Exited Sessions",
                Access::Change,
                false,
            )
            .with_search_terms(&["background host", "clean up", "acknowledge exited"]),
            TerminalAppCommand::RemoveExitedBackgroundSessions,
        ),
        (
            host_command(
                command_ids::RESTART_BACKGROUND_HOST,
                "Terminal: Background Host — Restart",
                Access::Destructive,
                true,
            )
            .with_search_terms(&[
                "background host",
                "restart host",
                "restart session host",
                "terminal daemon",
            ]),
            TerminalAppCommand::RestartBackgroundHost,
        ),
        (
            host_command(
                command_ids::QUIT_AND_STOP_ALL_SESSIONS,
                "Terminal: Background Host — Quit and Stop All Sessions",
                Access::Destructive,
                true,
            )
            .with_search_terms(&["background host", "quit and stop all sessions"]),
            TerminalAppCommand::QuitAndStopAllSessions,
        ),
        (
            host_command(
                command_ids::OPEN_BACKGROUND_SESSION,
                "Terminal: Open Background Session",
                Access::Change,
                false,
            )
            .with_result(opened_session_result)
            .with_search_terms(&["background host", "open terminal session"])
            .with_arg(ArgSpec::required(
                "session",
                ArgKind::Integer,
                "Background session id",
            )),
            TerminalAppCommand::OpenBackgroundSession,
        ),
        (
            host_command(
                command_ids::KILL_BACKGROUND_SESSION,
                "Terminal: Kill Background Session",
                Access::Destructive,
                true,
            )
            .with_search_terms(&["background host", "close terminal session"])
            .with_arg(ArgSpec::required(
                "session",
                ArgKind::Integer,
                "Background session id",
            )),
            TerminalAppCommand::KillBackgroundSession,
        ),
    ]
}

/// The classified descriptors the terminal owner registers in `Commands`.
pub fn command_descriptors() -> Vec<CommandDescriptor> {
    pane_commands()
        .into_iter()
        .map(|(descriptor, _)| descriptor)
        .chain(app_commands().into_iter().map(|(descriptor, _)| descriptor))
        .collect()
}

impl TerminalCommandProvider {
    pub fn commands(&self) -> Vec<CommandDescriptor> {
        let mut commands = pane_commands()
            .into_iter()
            .map(|(descriptor, _)| descriptor)
            .collect::<Vec<_>>();
        commands.extend(app_commands().into_iter().map(|(descriptor, _)| descriptor));
        commands
    }
}

/// Palette rows for the terminals of the background host. `tab` is the tab of
/// this window that shows the session, if any.
pub fn terminals_submenu(
    rows: impl IntoIterator<Item = (crate::BackgroundSession, Option<String>)>,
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
                let open_here = tab.is_some();
                let action = match tab {
                    Some(tab) => TerminalSubmenuAction::RevealTab(tab),
                    None => TerminalSubmenuAction::OpenBackground(session.id),
                };
                SubmenuItem::new(session.id.to_string(), title, action.into_submenu())
                    .with_subtitle(terminal_subtitle(&session, open_here))
                    .with_secondary(SubmenuSecondary {
                        label: "Close".to_string(),
                        action: TerminalSubmenuAction::KillBackground(session.id).into_submenu(),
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
        "not open in a tab"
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

/// Register terminal pane commands with their target and host-access checks.
pub fn register_commands(
    commands: &mut Commands,
    host: Rc<dyn TerminalHost>,
    app_host: Rc<dyn TerminalAppHost>,
) -> Result<(), CommandRegistryError> {
    for (descriptor, command) in pane_commands() {
        commands.register(descriptor, pane_handler(host.clone(), command))?;
    }
    for (descriptor, command) in app_commands() {
        commands.register(descriptor, app_handler(app_host.clone(), command))?;
    }
    Ok(())
}

fn pane_handler(host: Rc<dyn TerminalHost>, command: TerminalPaneCommand) -> Handler {
    Rc::new(move |call, cx| {
        let Some(pane) = call.target.pane.as_deref() else {
            return Task::ready(Err(CommandError::no_target(
                "the command needs a terminal pane",
            )));
        };
        let result = match command {
            TerminalPaneCommand::Clear => host.clear_terminal(pane, cx),
            TerminalPaneCommand::Reset => host.reset(pane, cx),
            TerminalPaneCommand::Copy => host.copy_selection(pane, cx),
            TerminalPaneCommand::Paste => host.paste(pane, cx),
            TerminalPaneCommand::ScrollToTop => host.scroll_to_top(pane, cx),
            TerminalPaneCommand::ScrollToBottom => host.scroll_to_bottom(pane, cx),
            TerminalPaneCommand::ScrollPageUp => host.scroll_page_up(pane, cx),
            TerminalPaneCommand::ScrollPageDown => host.scroll_page_down(pane, cx),
            TerminalPaneCommand::ScrollLineUp => host.scroll_line_up(pane, cx),
            TerminalPaneCommand::ScrollLineDown => host.scroll_line_down(pane, cx),
            TerminalPaneCommand::PasteText => host.paste_text(pane, cx),
            TerminalPaneCommand::ShowCharacterPalette => call
                .window
                .ok_or_else(|| CommandError::unavailable("no window available"))
                .and_then(|window| {
                    cx.update_window(window, |_, window, _| window.show_character_palette())
                        .map_err(|_| CommandError::unavailable("the window is gone"))
                })
                .map(|()| Value::Null),
            TerminalPaneCommand::Rename => {
                let Some(window) = call.window else {
                    return Task::ready(Err(CommandError::unavailable("no window available")));
                };
                let host = host.clone();
                let pane = pane.to_string();
                let result = cx
                    .update_window(window, move |_, window, cx| host.rename(&pane, window, cx))
                    .map_err(|_| CommandError::unavailable("the window is gone"))
                    .and_then(|result| result);
                return Task::ready(result);
            }
            TerminalPaneCommand::RestartShell => {
                let Some(window) = call.window else {
                    return Task::ready(Err(CommandError::unavailable("no window available")));
                };
                let host = host.clone();
                let pane = pane.to_string();
                let result = cx
                    .update_window(window, move |_, window, cx| {
                        host.restart_shell(&pane, window, cx)
                    })
                    .map_err(|_| CommandError::unavailable("the window is gone"))
                    .and_then(|result| result);
                return Task::ready(result);
            }
            TerminalPaneCommand::TakeResizeControl => host.take_resize_control(pane, cx),
            TerminalPaneCommand::ReconnectToHost => host.reconnect_to_host(pane, cx),
            TerminalPaneCommand::StartHostNewShell => {
                let Some(window) = call.window else {
                    return Task::ready(Err(CommandError::unavailable("no window available")));
                };
                let host = host.clone();
                let pane = pane.to_string();
                let result = cx
                    .update_window(window, move |_, window, cx| {
                        host.start_host_new_shell(&pane, window, cx)
                    })
                    .map_err(|_| CommandError::unavailable("the window is gone"))
                    .and_then(|result| result);
                return Task::ready(result);
            }
            TerminalPaneCommand::KillSession => {
                let Some(window) = call.window else {
                    return Task::ready(Err(CommandError::unavailable("no window available")));
                };
                let (reply, receiver) = decision_channel();
                let host = host.clone();
                let pane = pane.to_string();
                let actor = call.actor;
                let force = call.force;
                let result = cx
                    .update_window(window, move |_, window, cx| {
                        host.kill_session(&pane, actor, force, reply, window, cx)
                    })
                    .map_err(|_| CommandError::unavailable("the window is gone"))
                    .and_then(|result| result);
                return match result {
                    Ok(_) => cx.spawn(async move |_| match receiver.await {
                        Decision::Confirmed => Ok(Value::Null),
                        Decision::Cancelled => Err(CommandError::cancelled()),
                    }),
                    Err(error) => Task::ready(Err(error)),
                };
            }
        };
        Task::ready(result)
    })
}

fn app_handler(host: Rc<dyn TerminalAppHost>, command: TerminalAppCommand) -> Handler {
    Rc::new(move |call, cx| match command {
        TerminalAppCommand::ShowHostLog => {
            let result = call
                .window
                .ok_or_else(|| CommandError::unavailable("no window available"))
                .and_then(|window| {
                    cx.update_window(window, |_, window, cx| host.show_host_log(window, cx))
                        .map_err(|_| CommandError::unavailable("the window is gone"))
                        .and_then(|result| result)
                });
            Task::ready(result)
        }
        TerminalAppCommand::ShowHostStatus => {
            host.show_host_status(cx);
            Task::ready(Ok(Value::Null))
        }
        TerminalAppCommand::StartHost => {
            host.start_background_host(cx);
            Task::ready(Ok(Value::Null))
        }
        TerminalAppCommand::RemoveExitedBackgroundSessions => {
            host.remove_exited_background_sessions(cx);
            Task::ready(Ok(Value::Null))
        }
        TerminalAppCommand::RestartBackgroundHost => {
            if call.actor == Actor::Automation && !call.force {
                return Task::ready(Err(CommandError::confirmation_required(
                    "restarting the background host ends its sessions; repeat with `force`",
                )));
            }
            if call.actor == Actor::User {
                match request_settings_confirmation(&call, host.restart_confirmation_prompt(cx), cx)
                {
                    Ok(Some(receiver)) => {
                        return restart_after_confirmation(host.clone(), receiver, cx);
                    }
                    Ok(None) => {}
                    Err(error) => return Task::ready(Err(error)),
                }
            }
            host.restart_background_host(call.actor, call.force, cx)
        }
        TerminalAppCommand::QuitAndStopAllSessions => {
            if call.actor == Actor::Automation && !call.force {
                return Task::ready(Err(CommandError::confirmation_required(
                    "quitting and stopping all sessions requires confirmation; repeat with `force`",
                )));
            }
            if call.actor == Actor::User {
                match request_settings_confirmation(&call, host.quit_confirmation_prompt(cx), cx) {
                    Ok(Some(receiver)) => {
                        return quit_after_confirmation(host.clone(), receiver, cx)
                    }
                    Ok(None) => {}
                    Err(error) => return Task::ready(Err(error)),
                }
            }
            let (reply, receiver) = decision_channel();
            match host.quit_and_stop_all_sessions(call.actor, call.force, reply, cx) {
                Ok(_) => decision_task(receiver, cx),
                Err(error) => Task::ready(Err(error)),
            }
        }
        TerminalAppCommand::OpenBackgroundSession => {
            let session = match session_argument(&call.args) {
                Ok(session) => session,
                Err(error) => return Task::ready(Err(error)),
            };
            let Some(window) = call.window else {
                return Task::ready(Err(CommandError::unavailable("no window available")));
            };
            let host = host.clone();
            cx.update_window(window, move |_, window, cx| {
                host.open_background_session(session, window, cx)
            })
            .unwrap_or_else(|_| Task::ready(Err(CommandError::unavailable("the window is gone"))))
        }
        TerminalAppCommand::KillBackgroundSession => {
            let session = match session_argument(&call.args) {
                Ok(session) => session,
                Err(error) => return Task::ready(Err(error)),
            };
            let Some(window) = call.window else {
                return Task::ready(Err(CommandError::unavailable("no window available")));
            };
            let host = host.clone();
            cx.update_window(window, move |_, window, cx| {
                host.kill_background_session(session, call.actor, call.force, window, cx)
            })
            .unwrap_or_else(|_| Task::ready(Err(CommandError::unavailable("the window is gone"))))
        }
        TerminalAppCommand::ListResumeReports => {
            let reports = host.list_resume_reports(cx);
            cx.spawn(async move |_| {
                reports
                    .await
                    .map(|reports| {
                        Value::Array(
                            reports
                                .into_iter()
                                .map(|record| {
                                    let program = record
                                        .report
                                        .argv
                                        .as_ref()
                                        .and_then(|argv| argv.first())
                                        .cloned()
                                        .unwrap_or_default();
                                    serde_json::json!({
                                        "session": record.session,
                                        "pane": record.pane,
                                        "ownerPid": record.report.pid,
                                        "program": program,
                                        "cwd": record.report.cwd,
                                        "time": record.report.time,
                                        "trusted": false,
                                        "reason": "no_rule",
                                    })
                                })
                                .collect(),
                        )
                    })
                    .map_err(CommandError::failed)
            })
        }
        TerminalAppCommand::ClearResumeReport => {
            let (session, owner_pid) = match resume_report_arguments(&call.args) {
                Ok(arguments) => arguments,
                Err(error) => return Task::ready(Err(error)),
            };
            let cleared = host.clear_resume_report(session, owner_pid, cx);
            cx.spawn(async move |_| {
                cleared
                    .await
                    .map(|()| serde_json::json!({"cleared": true}))
                    .map_err(CommandError::failed)
            })
        }
    })
}

fn request_settings_confirmation(
    call: &labonair_commands::Call,
    prompt: ConfirmationPrompt,
    cx: &mut App,
) -> Result<Option<DecisionReceiver>, CommandError> {
    let Some(window) = call.window else {
        return Ok(None);
    };
    let (sender, receiver) = decision_channel();
    if labonair_commands::present_confirmation(window, prompt, sender, cx) {
        return Ok(Some(receiver));
    }
    let main_window = cx
        .try_global::<CommandServices>()
        .and_then(|services| services.main_window);
    if main_window.is_none_or(|main| main.window_id() != window.window_id()) {
        return Err(CommandError::unavailable(
            "confirmation could not be presented in the source window",
        ));
    }
    Ok(None)
}

fn restart_after_confirmation(
    host: Rc<dyn TerminalAppHost>,
    receiver: DecisionReceiver,
    cx: &mut App,
) -> Task<CommandResult> {
    cx.spawn(async move |cx| {
        if receiver.await != Decision::Confirmed {
            return Err(CommandError::cancelled());
        }
        let task = cx
            .update(|cx| host.restart_background_host(Actor::Automation, true, cx))
            .map_err(|_| CommandError::unavailable("the application is shutting down"))?;
        task.await
    })
}

fn quit_after_confirmation(
    host: Rc<dyn TerminalAppHost>,
    receiver: DecisionReceiver,
    cx: &mut App,
) -> Task<CommandResult> {
    cx.spawn(async move |cx| {
        if receiver.await != Decision::Confirmed {
            return Err(CommandError::cancelled());
        }
        let (reply, finished) = decision_channel();
        cx.update(|cx| host.quit_and_stop_all_sessions(Actor::Automation, true, reply, cx))
            .map_err(|_| CommandError::unavailable("the application is shutting down"))??;
        decision_result(finished.await)
    })
}

fn session_argument(args: &Value) -> Result<u64, CommandError> {
    args.get("session")
        .and_then(Value::as_u64)
        .filter(|session| *session > 0)
        .ok_or_else(|| CommandError::bad_args("`session` must be a positive integer"))
}

fn resume_report_arguments(args: &Value) -> Result<(u64, u32), CommandError> {
    let session = args
        .get("session")
        .and_then(Value::as_u64)
        .filter(|session| *session > 0)
        .ok_or_else(|| CommandError::bad_args("`session` must be a positive integer"))?;
    let owner_pid = args
        .get("ownerPid")
        .and_then(Value::as_u64)
        .and_then(|pid| u32::try_from(pid).ok())
        .filter(|pid| *pid > 0)
        .ok_or_else(|| CommandError::bad_args("`ownerPid` must be a positive 32-bit integer"))?;
    Ok((session, owner_pid))
}

fn decision_task(
    receiver: labonair_commands::DecisionReceiver,
    cx: &mut App,
) -> Task<CommandResult> {
    cx.spawn(async move |_| decision_result(receiver.await))
}

fn decision_result(decision: Decision) -> CommandResult {
    match decision {
        Decision::Confirmed => Ok(Value::Null),
        Decision::Cancelled => Err(CommandError::cancelled()),
    }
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
            restored: false,
        }
    }

    #[test]
    fn open_here_switches_tab_and_detached_opens_a_tab() {
        let snapshot = terminals_submenu([
            (session(1, true, false), Some("tab:7".to_string())),
            (session(2, false, false), None),
        ]);
        assert_eq!(
            snapshot.items[0].action,
            SubmenuAction::Run {
                id: CommandId::new("tab::Focus"),
                args: Value::Null,
                target: CommandTarget {
                    tab: Some("tab:7".into()),
                    ..CommandTarget::default()
                },
            }
        );
        assert_eq!(
            snapshot.items[0].subtitle.as_deref(),
            Some("/work/Ciel \u{b7} sleep \u{b7} open in a tab")
        );
        assert_eq!(
            snapshot.items[1].action,
            TerminalSubmenuAction::OpenBackground(2).into_submenu()
        );
        assert_eq!(
            snapshot.items[1].secondary.as_ref().map(|s| &s.action),
            Some(&TerminalSubmenuAction::KillBackground(2).into_submenu())
        );
    }

    #[test]
    fn states_are_distinguishable() {
        let sub = |attached, exited, here| terminal_subtitle(&session(1, attached, exited), here);
        assert!(sub(false, true, false).ends_with("exited"));
        assert!(sub(true, false, false).ends_with("open in another window"));
        assert!(sub(false, false, false).ends_with("not open in a tab"));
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
            command_ids::TAKE_RESIZE_CONTROL,
            command_ids::RECONNECT_TO_HOST,
            command_ids::START_HOST_NEW_SHELL,
            command_ids::START_HOST,
            command_ids::SHOW_HOST_STATUS,
            command_ids::SHOW_HOST_LOG,
            command_ids::REMOVE_EXITED_BACKGROUND_SESSIONS,
            command_ids::RESTART_BACKGROUND_HOST,
            command_ids::QUIT_AND_STOP_ALL_SESSIONS,
            command_ids::OPEN_BACKGROUND_SESSION,
            command_ids::KILL_BACKGROUND_SESSION,
            command_ids::LIST_RESUME_REPORTS,
            command_ids::CLEAR_RESUME_REPORT,
        ] {
            let name = id.action_name();
            let (ns, action) = name.split_once("::").expect("namespace::Action");
            assert_eq!(ns, "terminal");
            assert!(action.starts_with(|c: char| c.is_ascii_uppercase()));
            assert!(action.chars().all(|c| c.is_ascii_alphanumeric()));
            assert_eq!(by_id(id).section, "Terminal");
        }
        for descriptor in command_descriptors() {
            let name = descriptor.id.action_name();
            let (ns, action) = name.split_once("::").expect("namespace::Action");
            assert_eq!(ns, "terminal");
            assert!(action.starts_with(|c: char| c.is_ascii_uppercase()));
            assert!(action.chars().all(|c| c.is_ascii_alphanumeric()));
            assert_eq!(by_id(descriptor.id), descriptor);
        }
    }

    #[test]
    fn open_background_session_is_not_destructive() {
        let descriptor = by_id(command_ids::OPEN_BACKGROUND_SESSION);
        assert_eq!(descriptor.access, Access::Change);
        assert!(!descriptor.confirms);
    }

    #[test]
    fn host_commands_form_one_titled_group_and_keep_their_ids() {
        for (id, name) in [
            (
                command_ids::RESTART_BACKGROUND_HOST,
                "terminal::RestartBackgroundHost",
            ),
            (
                command_ids::QUIT_AND_STOP_ALL_SESSIONS,
                "terminal::QuitAndStopAllSessions",
            ),
        ] {
            assert_eq!(id.action_name(), name);
            assert!(by_id(id).title.starts_with("Terminal: "), "{name}");
        }
        for id in [
            command_ids::RESTART_BACKGROUND_HOST,
            command_ids::QUIT_AND_STOP_ALL_SESSIONS,
            command_ids::START_HOST,
            command_ids::SHOW_HOST_STATUS,
            command_ids::SHOW_HOST_LOG,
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
            command_ids::CLEAR,
            command_ids::RESET,
            command_ids::COPY,
            command_ids::PASTE,
            command_ids::PASTE_TEXT,
            command_ids::SCROLL_TO_TOP,
            command_ids::SCROLL_TO_BOTTOM,
            command_ids::SCROLL_PAGE_UP,
            command_ids::SCROLL_PAGE_DOWN,
            command_ids::SCROLL_LINE_UP,
            command_ids::SCROLL_LINE_DOWN,
            command_ids::SHOW_CHARACTER_PALETTE,
            command_ids::RENAME,
            command_ids::RESTART_SHELL,
            command_ids::TAKE_RESIZE_CONTROL,
            command_ids::RECONNECT_TO_HOST,
            command_ids::START_HOST_NEW_SHELL,
        ] {
            let d = by_id(id);
            assert!(d.is_available_in(Some(CommandContext::Terminal)));
            assert!(d.is_available_in(Some(CommandContext::SshTerminal)));
            assert!(!d.is_available_in(Some(CommandContext::Editor)));
            assert!(!d.is_available_in(None));
        }
    }

    #[test]
    fn pane_commands_are_terminal_scoped_and_kill_session_confirms() {
        let descriptors = command_descriptors();
        let pane_descriptors = descriptors
            .iter()
            .filter(|descriptor| descriptor.scope == Scope::Terminal)
            .collect::<Vec<_>>();
        assert_eq!(pane_descriptors.len(), 18);
        for descriptor in pane_descriptors {
            assert_eq!(descriptor.scope, Scope::Terminal, "{}", descriptor.id);
            assert!(!descriptor.target_required, "{}", descriptor.id);
            if descriptor.id == command_ids::KILL_SESSION {
                assert_eq!(descriptor.access, Access::Destructive);
                assert!(descriptor.confirms);
            } else {
                assert_eq!(descriptor.access, Access::Change, "{}", descriptor.id);
                assert!(!descriptor.confirms, "{}", descriptor.id);
            }
        }
    }

    #[test]
    fn app_host_commands_are_classified_and_registered() {
        let descriptors = command_descriptors()
            .into_iter()
            .filter(|descriptor| descriptor.scope == Scope::App)
            .collect::<Vec<_>>();
        assert_eq!(descriptors.len(), 10);
        for descriptor in &descriptors {
            if descriptor.id == command_ids::OPEN_BACKGROUND_SESSION {
                assert_eq!(
                    descriptor.result,
                    ResultSchema::object([
                        ("space", ResultSchema::any()),
                        ("tab", ResultSchema::string()),
                        ("pane", ResultSchema::string()),
                    ]),
                );
            } else if descriptor.id == command_ids::LIST_RESUME_REPORTS {
                assert_eq!(
                    descriptor.result,
                    ResultSchema::array(ResultSchema::object([
                        ("session", ResultSchema::integer()),
                        ("pane", ResultSchema::nullable_string()),
                        ("ownerPid", ResultSchema::integer()),
                        ("program", ResultSchema::string()),
                        ("cwd", ResultSchema::nullable_string()),
                        ("time", ResultSchema::integer()),
                        ("trusted", ResultSchema::boolean()),
                        ("reason", ResultSchema::string()),
                    ])),
                );
            } else if descriptor.id == command_ids::CLEAR_RESUME_REPORT {
                assert_eq!(
                    descriptor.result,
                    ResultSchema::object([("cleared", ResultSchema::boolean())]),
                );
                assert_eq!(descriptor.access, Access::Destructive);
                assert!(!descriptor.confirms);
            } else {
                assert_eq!(descriptor.result, ResultSchema::none(), "{}", descriptor.id);
            }
            assert!(descriptor.contexts.is_empty(), "{}", descriptor.id);
        }
        for id in [
            command_ids::SHOW_HOST_LOG,
            command_ids::SHOW_HOST_STATUS,
            command_ids::START_HOST,
            command_ids::REMOVE_EXITED_BACKGROUND_SESSIONS,
        ] {
            assert!(descriptors
                .iter()
                .any(|descriptor| { descriptor.id == id && !descriptor.confirms }));
        }
        for id in [
            command_ids::RESTART_BACKGROUND_HOST,
            command_ids::QUIT_AND_STOP_ALL_SESSIONS,
            command_ids::KILL_BACKGROUND_SESSION,
        ] {
            assert!(descriptors.iter().any(|descriptor| {
                descriptor.id == id
                    && descriptor.access == Access::Destructive
                    && descriptor.confirms
            }));
        }
        assert!(descriptors.iter().any(|descriptor| {
            descriptor.id == command_ids::START_HOST && descriptor.scope == Scope::App
        }));
    }
}

#[cfg(test)]
mod host_command_tests {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use gpui::{App, Task, TestAppContext, Window};
    use labonair_commands::Call;
    use labonair_commands_core::{
        Actor, CommandErrorCode, CommandResult, HostAccess, ResolvedTarget,
    };

    use super::*;

    struct PaneHost;

    impl TerminalHost for PaneHost {
        fn clear_terminal(&self, _: &str, _: &mut App) -> CommandResult {
            Ok(Value::Null)
        }
        fn copy_selection(&self, _: &str, _: &mut App) -> CommandResult {
            Ok(Value::Null)
        }
        fn paste(&self, _: &str, _: &mut App) -> CommandResult {
            Ok(Value::Null)
        }
        fn scroll_to_top(&self, _: &str, _: &mut App) -> CommandResult {
            Ok(Value::Null)
        }
        fn scroll_to_bottom(&self, _: &str, _: &mut App) -> CommandResult {
            Ok(Value::Null)
        }
        fn reset(&self, _: &str, _: &mut App) -> CommandResult {
            Ok(Value::Null)
        }
        fn scroll_page_up(&self, _: &str, _: &mut App) -> CommandResult {
            Ok(Value::Null)
        }
        fn scroll_page_down(&self, _: &str, _: &mut App) -> CommandResult {
            Ok(Value::Null)
        }
        fn scroll_line_up(&self, _: &str, _: &mut App) -> CommandResult {
            Ok(Value::Null)
        }
        fn scroll_line_down(&self, _: &str, _: &mut App) -> CommandResult {
            Ok(Value::Null)
        }
        fn paste_text(&self, _: &str, _: &mut App) -> CommandResult {
            Ok(Value::Null)
        }
        fn rename(&self, _: &str, _: &mut Window, _: &mut App) -> CommandResult {
            Ok(Value::Null)
        }
        fn restart_shell(&self, _: &str, _: &mut Window, _: &mut App) -> CommandResult {
            Ok(Value::Null)
        }
        fn take_resize_control(&self, _: &str, _: &mut App) -> CommandResult {
            Ok(Value::Null)
        }
        fn reconnect_to_host(&self, _: &str, _: &mut App) -> CommandResult {
            Ok(Value::Null)
        }
        fn start_host_new_shell(&self, _: &str, _: &mut Window, _: &mut App) -> CommandResult {
            Ok(Value::Null)
        }
        fn kill_session(
            &self,
            _: &str,
            _: Actor,
            _: bool,
            reply: DecisionSender,
            _: &mut Window,
            _: &mut App,
        ) -> CommandResult {
            reply.send(Decision::Confirmed);
            Ok(Value::Null)
        }
    }

    #[derive(Default)]
    struct AppHost {
        restarts: Rc<Cell<usize>>,
        reports: Vec<ResumeReportRecord>,
        clear_error: Option<String>,
    }

    impl TerminalAppHost for AppHost {
        fn quit_and_stop_all_sessions(
            &self,
            _: Actor,
            _: bool,
            reply: DecisionSender,
            _: &mut App,
        ) -> CommandResult {
            reply.send(Decision::Confirmed);
            Ok(Value::Null)
        }

        fn restart_background_host(&self, _: Actor, _: bool, _: &mut App) -> Task<CommandResult> {
            self.restarts.set(self.restarts.get() + 1);
            Task::ready(Ok(Value::Null))
        }

        fn start_background_host(&self, _: &mut App) {}
        fn show_host_status(&self, _: &mut App) {}
        fn show_host_log(&self, _: &mut Window, _: &mut App) -> CommandResult {
            Ok(Value::Null)
        }
        fn remove_exited_background_sessions(&self, _: &mut App) {}

        fn open_background_session(
            &self,
            _: u64,
            _: &mut Window,
            _: &mut App,
        ) -> Task<CommandResult> {
            Task::ready(Ok(Value::Null))
        }

        fn kill_background_session(
            &self,
            _: u64,
            _: Actor,
            _: bool,
            _: &mut Window,
            _: &mut App,
        ) -> Task<CommandResult> {
            Task::ready(Ok(Value::Null))
        }

        fn list_resume_reports(
            &self,
            _: &mut App,
        ) -> Task<Result<Vec<ResumeReportRecord>, String>> {
            Task::ready(Ok(self.reports.clone()))
        }

        fn clear_resume_report(&self, _: u64, _: u32, _: &mut App) -> Task<Result<(), String>> {
            Task::ready(self.clear_error.clone().map_or(Ok(()), Err))
        }
    }

    fn call(actor: Actor, force: bool) -> Call {
        Call {
            args: Value::Null,
            actor,
            target: ResolvedTarget::default(),
            explicit_target: false,
            window: None,
            force,
            hosts: HostAccess::unrestricted(),
        }
    }

    fn run_handler(cx: &mut TestAppContext, handler: Handler, call: Call) -> CommandResult {
        let answer = Rc::new(RefCell::new(None));
        let answer_in_task = answer.clone();
        cx.update(|cx| {
            let task = handler(call, cx);
            cx.spawn(async move |_| *answer_in_task.borrow_mut() = Some(task.await))
                .detach();
        });
        cx.run_until_parked();
        let result = answer.borrow_mut().take().expect("handler answer");
        result
    }

    #[gpui::test]
    fn restart_background_host_without_force_requires_confirmation_for_automation(
        cx: &mut TestAppContext,
    ) {
        let restarts = Rc::new(Cell::new(0));
        let host = Rc::new(AppHost {
            restarts: restarts.clone(),
            ..AppHost::default()
        });
        let result = run_handler(
            cx,
            app_handler(host, TerminalAppCommand::RestartBackgroundHost),
            call(Actor::Automation, false),
        );
        assert_eq!(
            result.expect_err("confirmation required").code,
            CommandErrorCode::ConfirmationRequired
        );
        assert_eq!(restarts.get(), 0);
    }

    #[gpui::test]
    fn restart_background_host_with_force_runs(cx: &mut TestAppContext) {
        let restarts = Rc::new(Cell::new(0));
        let host = Rc::new(AppHost {
            restarts: restarts.clone(),
            ..AppHost::default()
        });
        let result = run_handler(
            cx,
            app_handler(host, TerminalAppCommand::RestartBackgroundHost),
            call(Actor::Automation, true),
        );
        assert_eq!(result, Ok(Value::Null));
        assert_eq!(restarts.get(), 1);
    }

    #[gpui::test]
    fn settings_confirmation_failure_does_not_fall_back_to_the_app_window(cx: &mut TestAppContext) {
        cx.add_empty_window();
        let main_window = cx.update(|cx| cx.windows()[0]);
        cx.add_empty_window();
        let settings_window = cx.update(|cx| cx.windows()[1]);
        cx.update(|cx| {
            cx.set_global(CommandServices {
                main_window: Some(main_window),
                confirmation_presenter: Some(Rc::new(|_, _, _, _| false)),
                ..Default::default()
            })
        });

        let restarts = Rc::new(Cell::new(0));
        let host = Rc::new(AppHost {
            restarts: restarts.clone(),
            ..AppHost::default()
        });
        let handler = app_handler(host, TerminalAppCommand::RestartBackgroundHost);
        let mut settings_call = call(Actor::User, false);
        settings_call.window = Some(settings_window);
        let result = run_handler(cx, handler.clone(), settings_call);
        assert_eq!(
            result
                .expect_err("Settings cannot present its confirmation")
                .code,
            CommandErrorCode::Unavailable
        );
        assert_eq!(restarts.get(), 0);

        let mut app_call = call(Actor::User, false);
        app_call.window = Some(main_window);
        assert_eq!(run_handler(cx, handler, app_call), Ok(Value::Null));
        assert_eq!(restarts.get(), 1);
    }

    #[test]
    fn start_host_is_a_registered_command() {
        let mut commands = Commands::default();
        let host = Rc::new(AppHost {
            restarts: Rc::new(Cell::new(0)),
            ..AppHost::default()
        });
        register_commands(&mut commands, Rc::new(PaneHost), host).expect("command registration");
        assert!(commands.descriptor(command_ids::START_HOST).is_some());
    }

    #[gpui::test]
    fn list_resume_reports_omits_argv_and_marks_records_untrusted(cx: &mut TestAppContext) {
        let host = Rc::new(AppHost {
            reports: vec![ResumeReportRecord {
                session: 8,
                pane: Some("pane-tag".into()),
                report: crate::resume_protocol::ResumeReport {
                    pid: 321,
                    time: 1234,
                    argv: Some(vec!["cargo".into(), "--token=private".into()]),
                    cwd: Some("/work".into()),
                    clear: false,
                },
            }],
            ..AppHost::default()
        });
        let result = run_handler(
            cx,
            app_handler(host, TerminalAppCommand::ListResumeReports),
            call(Actor::Automation, false),
        );
        assert_eq!(
            result,
            Ok(serde_json::json!([{
                "session": 8,
                "pane": "pane-tag",
                "ownerPid": 321,
                "program": "cargo",
                "cwd": "/work",
                "time": 1234,
                "trusted": false,
                "reason": "no_rule",
            }]))
        );
    }

    #[gpui::test]
    fn clear_resume_report_with_session_zero_is_bad_args(cx: &mut TestAppContext) {
        let host = Rc::new(AppHost::default());
        let mut call = call(Actor::Automation, false);
        call.args = serde_json::json!({"session": 0, "ownerPid": 1});
        let result = run_handler(
            cx,
            app_handler(host, TerminalAppCommand::ClearResumeReport),
            call,
        );
        assert_eq!(
            result.expect_err("zero session is invalid").code,
            CommandErrorCode::BadArgs
        );
    }

    #[gpui::test]
    fn resume_host_not_answering_is_failed(cx: &mut TestAppContext) {
        let host = Rc::new(AppHost {
            clear_error: Some("background host did not answer within 3 s".into()),
            ..AppHost::default()
        });
        let mut call = call(Actor::Automation, false);
        call.args = serde_json::json!({"session": 1, "ownerPid": 123});
        let result = run_handler(
            cx,
            app_handler(host, TerminalAppCommand::ClearResumeReport),
            call,
        );
        let error = result.expect_err("host error");
        assert_eq!(error.code, CommandErrorCode::Failed);
        assert_eq!(error.message, "background host did not answer within 3 s");
    }
}
