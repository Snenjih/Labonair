// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Workspace-owned command metadata and composition adapters.
//!
//! The workspace capability contributes its discoverable commands and their
//! executable handlers without importing the palette UI or application shell.

use labonair_commands::{decision_channel, Commands, ConfirmationPrompt, Decision};
use std::rc::Rc;

use gpui::{App, Entity, Task, Window};
use labonair_command_palette_core::{
    CommandSubmenu, SubmenuAction, SubmenuDescriptor, SubmenuItem, SubmenuSnapshot,
};
use labonair_commands_core::{Actor, CommandError, CommandRegistryError};
use labonair_commands_core::{CommandContext, CommandIcon, CommandId};
use labonair_terminal::command_provider::{ResumeReportRecord, TerminalAppHost, TerminalHost};
use labonair_terminal::Scroll;
use serde::Deserialize;

use crate::command_ids;
use crate::Workspace;

/// Opens the Hosts or SFTP host picker for a host-less tab command.
pub type HostPicker = Rc<dyn Fn(bool, &mut Window, &mut App)>;

#[derive(Deserialize)]
struct HostOpenArgs {
    host: Option<String>,
    cwd: Option<String>,
}

#[derive(Deserialize)]
struct ForwardEditorArgs {
    host: Option<String>,
    forward: Option<String>,
    quick: Option<String>,
}

#[derive(Deserialize)]
struct HostForwardArgs {
    host: String,
    forward: String,
}

#[derive(Deserialize)]
struct StartSavedArgs {
    host: Option<String>,
}

#[derive(Deserialize)]
struct ForwardIdArgs {
    forward: String,
}

#[derive(Deserialize)]
struct JumpRouteArgs {
    host: String,
    route: Vec<String>,
}

/// Register the Hosts-owned SSH/SFTP tab commands with Workspace execution.
pub fn register_host_commands(
    commands: &mut Commands,
    workspace: &Entity<Workspace>,
    picker: HostPicker,
) -> Result<(), CommandRegistryError> {
    for (descriptor, sftp) in [
        (
            labonair_hosts::command_provider::new_ssh_descriptor(),
            false,
        ),
        (
            labonair_hosts::command_provider::new_sftp_descriptor(),
            true,
        ),
    ] {
        let workspace = workspace.downgrade();
        let picker = picker.clone();
        commands.register(
            descriptor,
            Rc::new(move |call, cx| {
                let args = match serde_json::from_value::<HostOpenArgs>(call.args) {
                    Ok(args) => args,
                    Err(error) => {
                        return Task::ready(Err(CommandError::bad_args(error.to_string())))
                    }
                };
                let Some(host_id) = args.host else {
                    if call.actor == Actor::Automation {
                        return Task::ready(Err(CommandError::bad_args("`host` is required")));
                    }
                    let Some(window) = call.window else {
                        return Task::ready(Err(CommandError::unavailable("no window available")));
                    };
                    return match window.update(cx, |_, window, cx| picker(sftp, window, cx)) {
                        Ok(()) => Task::ready(Ok(serde_json::Value::Null)),
                        Err(_) => Task::ready(Err(CommandError::unavailable("the window is gone"))),
                    };
                };
                let request = if sftp {
                    labonair_hosts::HostOpenRequest::sftp(host_id)
                } else {
                    labonair_hosts::HostOpenRequest::ssh(host_id)
                };
                let request = match args.cwd {
                    Some(cwd) if !sftp => {
                        if !cwd.starts_with('/') {
                            return Task::ready(Err(CommandError::bad_args(
                                "`cwd` must be an absolute remote path",
                            )));
                        }
                        request.in_dir(cwd)
                    }
                    _ => request,
                };
                let Some(window) = call.window else {
                    return Task::ready(Err(CommandError::unavailable("no window available")));
                };
                let opened = window
                    .update(cx, |_, window, cx| {
                        workspace.update(cx, |workspace, cx| {
                            workspace.open_host_command(request, window, cx)
                        })
                    })
                    .map_err(|_| CommandError::unavailable("the window is gone"))
                    .and_then(|result| {
                        result.map_err(|_| CommandError::unavailable("the workspace is gone"))?
                    });
                match opened {
                    Ok(created) => created.into_task(cx),
                    Err(error) => Task::ready(Err(error)),
                }
            }),
        )?;
    }
    Ok(())
}

/// Register saved-forward start and stop operations against Workspace state.
pub fn register_forwards_commands(
    commands: &mut Commands,
    workspace: &Entity<Workspace>,
) -> Result<(), CommandRegistryError> {
    let editor_workspace = workspace.downgrade();
    let new_editor_workspace = editor_workspace.clone();
    commands.register(
        labonair_forwards::palette::open_editor_command_descriptor(),
        Rc::new(move |call, cx| {
            if call.actor == Actor::Automation {
                return Task::ready(Err(CommandError::unavailable(
                    "the port-forward editor requires the user interface",
                )));
            }
            let args = match serde_json::from_value::<ForwardEditorArgs>(call.args) {
                Ok(args) => args,
                Err(error) => return Task::ready(Err(CommandError::bad_args(error.to_string()))),
            };
            let quick = match args.quick.as_deref() {
                Some(quick) => match labonair_forwards::parse_quick(quick) {
                    Ok(quick) => Some(quick),
                    Err(error) => {
                        return Task::ready(Err(CommandError::bad_args(error.to_string())))
                    }
                },
                None => None,
            };
            if args.forward.is_some() && quick.is_some() {
                return Task::ready(Err(CommandError::bad_args(
                    "`quick` cannot be combined with `forward`",
                )));
            }
            let result = new_editor_workspace
                .update(cx, |workspace, cx| {
                    let edit = workspace.port_forwards().update(cx, |forwards, cx| {
                        forwards.editor_request(args.host.as_deref(), args.forward.as_deref(), cx)
                    })?;
                    cx.emit(crate::WorkspaceEvent::OpenForwardEditor {
                        host_id: args.host,
                        quick,
                        edit,
                    });
                    Ok::<_, CommandError>(())
                })
                .map_err(|_| CommandError::unavailable("the workspace is gone"))
                .and_then(|result| result);
            Task::ready(result.map(|()| serde_json::Value::Null))
        }),
    )?;

    let new_workspace = workspace.downgrade();
    commands.register(
        labonair_forwards::palette::new_descriptor(),
        Rc::new(move |call, cx| {
            let args = match serde_json::from_value::<ForwardNewArgs>(call.args) {
                Ok(args) => args,
                Err(error) => return Task::ready(Err(CommandError::bad_args(error.to_string()))),
            };
            if let Some(quick) = args.quick {
                if call.actor == Actor::User {
                    let parsed = match labonair_forwards::parse_quick(&quick) {
                        Ok(parsed) => parsed,
                        Err(error) => {
                            return Task::ready(Err(CommandError::bad_args(error.to_string())))
                        }
                    };
                    let result = editor_workspace
                        .update(cx, |workspace, cx| {
                            let edit = workspace.port_forwards().update(cx, |forwards, cx| {
                                forwards.editor_request(Some(&args.host), None, cx)
                            })?;
                            cx.emit(crate::WorkspaceEvent::OpenForwardEditor {
                                host_id: Some(args.host),
                                quick: Some(parsed),
                                edit,
                            });
                            Ok::<_, CommandError>(())
                        })
                        .map_err(|_| CommandError::unavailable("the workspace is gone"))
                        .and_then(|result| result);
                    return Task::ready(result.map(|()| serde_json::Value::Null));
                }
                let result = new_workspace
                    .update(cx, |workspace, cx| {
                        workspace.port_forwards().update(cx, |forwards, cx| {
                            forwards.new_command(&args.host, &quick, call.force, cx)
                        })
                    })
                    .map_err(|_| CommandError::unavailable("the workspace is gone"))
                    .and_then(|result| result);
                return Task::ready(result);
            }
            if call.actor == Actor::Automation {
                return Task::ready(Err(CommandError::bad_args(
                    "`quick` is required for automation",
                )));
            }
            let result = editor_workspace
                .update(cx, |workspace, cx| {
                    let valid = workspace.port_forwards().update(cx, |forwards, cx| {
                        forwards.editor_request(Some(&args.host), None, cx)
                    })?;
                    cx.emit(crate::WorkspaceEvent::OpenForwardEditor {
                        host_id: Some(args.host),
                        quick: None,
                        edit: valid,
                    });
                    Ok::<_, CommandError>(())
                })
                .map_err(|_| CommandError::unavailable("the workspace is gone"))
                .and_then(|result| result);
            Task::ready(result.map(|()| serde_json::Value::Null))
        }),
    )?;

    for (descriptor, operation) in [
        (
            labonair_forwards::palette::start_descriptor(),
            ForwardsOperation::Start,
        ),
        (
            labonair_forwards::palette::toggle_descriptor(),
            ForwardsOperation::Toggle,
        ),
        (
            labonair_forwards::palette::start_saved_descriptor(),
            ForwardsOperation::StartSaved,
        ),
        (
            labonair_forwards::palette::stop_descriptor(),
            ForwardsOperation::Stop,
        ),
        (
            labonair_forwards::palette::stop_all_descriptor(),
            ForwardsOperation::StopAll,
        ),
        (
            labonair_forwards::palette::manage_descriptor(),
            ForwardsOperation::Manage,
        ),
        (
            labonair_forwards::palette::open_in_browser_descriptor(),
            ForwardsOperation::OpenInBrowser,
        ),
        (
            labonair_forwards::palette::copy_address_descriptor(),
            ForwardsOperation::CopyAddress,
        ),
        (
            labonair_forwards::palette::edit_jump_route_descriptor(),
            ForwardsOperation::EditJumpRoute,
        ),
        (
            labonair_forwards::palette::open_ssh_via_descriptor(),
            ForwardsOperation::OpenSshVia,
        ),
    ] {
        let workspace = workspace.downgrade();
        commands.register(
            descriptor,
            Rc::new(move |call, cx| match operation {
                ForwardsOperation::Start => {
                    let args = match serde_json::from_value::<HostForwardArgs>(call.args) {
                        Ok(args) => args,
                        Err(error) => {
                            return Task::ready(Err(CommandError::bad_args(error.to_string())))
                        }
                    };
                    Task::ready(
                        workspace
                            .update(cx, |workspace, cx| {
                                workspace.port_forwards().update(cx, |forwards, cx| {
                                    forwards.start_saved_command(&args.host, &args.forward, cx)
                                })
                            })
                            .map_err(|_| CommandError::unavailable("the workspace is gone"))
                            .and_then(|result| result),
                    )
                }
                ForwardsOperation::Toggle => {
                    let args = match serde_json::from_value::<HostForwardArgs>(call.args) {
                        Ok(args) => args,
                        Err(error) => {
                            return Task::ready(Err(CommandError::bad_args(error.to_string())))
                        }
                    };
                    Task::ready(
                        workspace
                            .update(cx, |workspace, cx| {
                                workspace.port_forwards().update(cx, |forwards, cx| {
                                    forwards.toggle_command(&args.host, &args.forward, cx)
                                })
                            })
                            .map_err(|_| CommandError::unavailable("the workspace is gone"))
                            .and_then(|result| result),
                    )
                }
                ForwardsOperation::StartSaved => {
                    let args = match serde_json::from_value::<StartSavedArgs>(call.args) {
                        Ok(args) => args,
                        Err(error) => {
                            return Task::ready(Err(CommandError::bad_args(error.to_string())))
                        }
                    };
                    let Some(host) = args.host else {
                        return Task::ready(Err(CommandError::bad_args(
                            "`host` is required to start saved forwards",
                        )));
                    };
                    Task::ready(
                        workspace
                            .update(cx, |workspace, cx| {
                                workspace.port_forwards().update(cx, |forwards, cx| {
                                    forwards.start_saved_for_host(&host, cx)
                                })
                            })
                            .map_err(|_| CommandError::unavailable("the workspace is gone"))
                            .and_then(|result| result),
                    )
                }
                ForwardsOperation::Stop => {
                    let args = match serde_json::from_value::<ForwardIdArgs>(call.args) {
                        Ok(args) => args,
                        Err(error) => {
                            return Task::ready(Err(CommandError::bad_args(error.to_string())))
                        }
                    };
                    Task::ready(
                        workspace
                            .update(cx, |workspace, cx| {
                                workspace
                                    .port_forwards()
                                    .update(cx, |forwards, _| forwards.stop_command(&args.forward))
                            })
                            .map_err(|_| CommandError::unavailable("the workspace is gone"))
                            .and_then(|result| result),
                    )
                }
                ForwardsOperation::StopAll => Task::ready(
                    workspace
                        .update(cx, |workspace, cx| {
                            workspace
                                .port_forwards()
                                .update(cx, |forwards, _| forwards.stop_all_command())
                        })
                        .map_err(|_| CommandError::unavailable("the workspace is gone")),
                ),
                ForwardsOperation::Manage => Task::ready(
                    workspace
                        .update(cx, |workspace, cx| workspace.open_hosts_settings(cx))
                        .map(|()| serde_json::Value::Null)
                        .map_err(|_| CommandError::unavailable("the workspace is gone")),
                ),
                ForwardsOperation::OpenInBrowser => {
                    let args = match serde_json::from_value::<ForwardIdArgs>(call.args) {
                        Ok(args) => args,
                        Err(error) => {
                            return Task::ready(Err(CommandError::bad_args(error.to_string())))
                        }
                    };
                    Task::ready(
                        workspace
                            .update(cx, |workspace, cx| {
                                workspace.port_forwards().update(cx, |forwards, cx| {
                                    forwards.open_in_browser_command(&args.forward, cx)
                                })
                            })
                            .map_err(|_| CommandError::unavailable("the workspace is gone"))
                            .and_then(|result| result),
                    )
                }
                ForwardsOperation::CopyAddress => {
                    let args = match serde_json::from_value::<ForwardIdArgs>(call.args) {
                        Ok(args) => args,
                        Err(error) => {
                            return Task::ready(Err(CommandError::bad_args(error.to_string())))
                        }
                    };
                    Task::ready(
                        workspace
                            .update(cx, |workspace, cx| {
                                workspace.port_forwards().update(cx, |forwards, cx| {
                                    forwards.copy_address_command(&args.forward, cx)
                                })
                            })
                            .map_err(|_| CommandError::unavailable("the workspace is gone"))
                            .and_then(|result| result),
                    )
                }
                ForwardsOperation::EditJumpRoute => {
                    let args = match serde_json::from_value::<HostIdArgs>(call.args) {
                        Ok(args) => args,
                        Err(error) => {
                            return Task::ready(Err(CommandError::bad_args(error.to_string())))
                        }
                    };
                    if call.actor == Actor::Automation {
                        return Task::ready(Err(CommandError::unavailable(
                            "editing a jump route requires the user interface",
                        )));
                    }
                    labonair_commands::dispatch_user(
                        cx,
                        labonair_hosts::command_ids::HOST_EDIT,
                        serde_json::json!({"host": args.host}),
                    );
                    Task::ready(Ok(serde_json::Value::Null))
                }
                ForwardsOperation::OpenSshVia => {
                    let args = match serde_json::from_value::<JumpRouteArgs>(call.args) {
                        Ok(args) => args,
                        Err(error) => {
                            return Task::ready(Err(CommandError::bad_args(error.to_string())))
                        }
                    };
                    let Some(window) = call.window else {
                        return Task::ready(Err(CommandError::unavailable("no window available")));
                    };
                    let result = window
                        .update(cx, |_, window, cx| {
                            workspace.update(cx, |workspace, cx| {
                                workspace.open_host_command(
                                    labonair_hosts::HostOpenRequest::ssh_via(args.host, args.route),
                                    window,
                                    cx,
                                )
                            })
                        })
                        .map_err(|_| CommandError::unavailable("the window is gone"))
                        .and_then(|result| {
                            result
                                .map_err(|_| CommandError::unavailable("the workspace is gone"))?
                        });
                    match result {
                        Ok(created) => created.into_task(cx),
                        Err(error) => Task::ready(Err(error)),
                    }
                }
            }),
        )?;
    }

    let delete_workspace = workspace.clone();
    commands.register(
        labonair_forwards::palette::delete_descriptor(),
        Rc::new(move |call, cx| {
            let args = match serde_json::from_value::<HostForwardArgs>(call.args) {
                Ok(args) => args,
                Err(error) => return Task::ready(Err(CommandError::bad_args(error.to_string()))),
            };
            delete_saved_forward(
                delete_workspace.clone(),
                args.host,
                args.forward,
                call.actor,
                call.force,
                cx,
            )
        }),
    )?;
    Ok(())
}

#[derive(Clone, Copy)]
enum ForwardsOperation {
    Start,
    Toggle,
    StartSaved,
    Stop,
    StopAll,
    Manage,
    OpenInBrowser,
    CopyAddress,
    EditJumpRoute,
    OpenSshVia,
}

#[derive(Deserialize)]
struct ForwardNewArgs {
    host: String,
    quick: Option<String>,
}

#[derive(Deserialize)]
struct HostIdArgs {
    host: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ForwardDeleteFlow {
    AskUser,
    RequireAutomationForce,
    Delete,
}

fn forward_delete_flow(actor: Actor, force: bool) -> ForwardDeleteFlow {
    match (actor, force) {
        (Actor::User, _) => ForwardDeleteFlow::AskUser,
        (Actor::Automation, false) => ForwardDeleteFlow::RequireAutomationForce,
        (Actor::Automation, true) => ForwardDeleteFlow::Delete,
    }
}

fn delete_saved_forward(
    workspace: Entity<Workspace>,
    host: String,
    forward: String,
    actor: Actor,
    force: bool,
    cx: &mut App,
) -> Task<Result<serde_json::Value, CommandError>> {
    let target_check = workspace.update(cx, |workspace, cx| {
        workspace.port_forwards().update(cx, |forwards, cx| {
            forwards
                .saved_forward_command(&host, &forward, cx)
                .map(|_| ())
        })
    });
    if let Err(error) = target_check {
        return Task::ready(Err(error));
    }
    let flow = forward_delete_flow(actor, force);
    if flow == ForwardDeleteFlow::RequireAutomationForce {
        return Task::ready(Err(CommandError::confirmation_required(
            "deleting a saved forward requires confirmation; pass `force: true` to proceed",
        )));
    }
    let manager = workspace.update(cx, |workspace, cx| {
        if flow == ForwardDeleteFlow::AskUser {
            workspace.open_hosts_settings(cx);
        }
        workspace.hosts_view()
    });
    if flow == ForwardDeleteFlow::AskUser {
        let (reply, receiver) = decision_channel();
        if let Err(error) = manager.update(cx, |view, cx| {
            view.request_delete_forward(&host, &forward, reply, cx)
        }) {
            return Task::ready(Err(CommandError::unavailable(error.to_string())));
        }
        cx.spawn(async move |cx| {
            if receiver.await != Decision::Confirmed {
                return Err(CommandError::cancelled());
            }
            let task = cx
                .update(|cx| {
                    manager.update(cx, |view, cx| {
                        view.delete_saved_forward_command(host.clone(), forward.clone(), cx)
                    })
                })
                .map_err(|_| CommandError::unavailable("the application is shutting down"))?;
            let result = task.await?;
            cx.update(|cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace
                        .port_forwards()
                        .update(cx, |forwards, _| forwards.stop_forward_if_running(&forward));
                })
            })
            .map_err(|_| CommandError::unavailable("the application is shutting down"))?;
            Ok(result)
        })
    } else {
        let task = manager.update(cx, |view, cx| {
            view.delete_saved_forward_command(host.clone(), forward.clone(), cx)
        });
        let workspace = workspace.downgrade();
        cx.spawn(async move |cx| {
            let result = task.await?;
            cx.update(|cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace
                        .port_forwards()
                        .update(cx, |forwards, _| forwards.stop_forward_if_running(&forward));
                })
            })
            .map_err(|_| CommandError::unavailable("the application is shutting down"))?
            .map_err(|_| CommandError::unavailable("the workspace is gone"))?;
            Ok(result)
        })
    }
}

struct WorkspaceTerminalHost(Entity<Workspace>);

fn terminal_pane(
    workspace: &Workspace,
    public_id: &str,
    cx: &App,
) -> Result<(u64, crate::pane::PaneId), CommandError> {
    let (tab, pane) = workspace.pane_with_public_id(public_id, cx)?;
    if workspace.panes.terminal(pane).is_none() {
        return Err(CommandError::unavailable("the pane is not a terminal"));
    }
    Ok((tab, pane))
}

impl WorkspaceTerminalHost {
    fn with_terminal(
        &self,
        public_id: &str,
        cx: &mut App,
        operation: impl FnOnce(
            &mut Workspace,
            u64,
            crate::pane::PaneId,
            &mut gpui::Context<Workspace>,
        ) -> Result<serde_json::Value, CommandError>,
    ) -> Result<serde_json::Value, CommandError> {
        self.0.update(cx, |workspace, cx| {
            terminal_pane(workspace, public_id, cx)
                .and_then(|(tab, pane)| operation(workspace, tab, pane, cx))
        })
    }

    fn with_terminal_and_window(
        &self,
        public_id: &str,
        window: &mut Window,
        cx: &mut App,
        operation: impl FnOnce(
            &mut Workspace,
            u64,
            crate::pane::PaneId,
            &mut Window,
            &mut gpui::Context<Workspace>,
        ) -> Result<serde_json::Value, CommandError>,
    ) -> Result<serde_json::Value, CommandError> {
        self.0.update(cx, |workspace, cx| {
            terminal_pane(workspace, public_id, cx)
                .and_then(|(tab, pane)| operation(workspace, tab, pane, window, cx))
        })
    }

    fn scroll(
        &self,
        pane: &str,
        amount: Scroll,
        cx: &mut App,
    ) -> Result<serde_json::Value, CommandError> {
        self.with_terminal(pane, cx, |workspace, _, pane, cx| {
            let view = workspace
                .panes
                .terminal(pane)
                .ok_or_else(|| CommandError::unavailable("the terminal pane is gone"))?;
            view.view.read(cx).scroll(amount);
            Ok(serde_json::Value::Null)
        })
    }
}

/// Surfaces that live in a pane: the `pane::*` commands are offered in all of
/// them (the key context `Pane` wraps every pane).
pub(crate) const PANE_CONTEXTS: &[CommandContext] = &[
    CommandContext::Terminal,
    CommandContext::SshTerminal,
    CommandContext::Editor,
    CommandContext::EditorVim,
    CommandContext::EditorHelix,
    CommandContext::Preview,
    CommandContext::Sftp,
];

impl TerminalHost for WorkspaceTerminalHost {
    fn clear_terminal(&self, pane: &str, cx: &mut App) -> Result<serde_json::Value, CommandError> {
        self.with_terminal(pane, cx, |workspace, _, pane, cx| {
            let view = workspace
                .panes
                .terminal(pane)
                .ok_or_else(|| CommandError::unavailable("the terminal pane is gone"))?;
            let _ = view.view.read(cx).handle().write(b"\x1b[2J\x1b[H");
            Ok(serde_json::Value::Null)
        })
    }

    fn copy_selection(&self, pane: &str, cx: &mut App) -> Result<serde_json::Value, CommandError> {
        self.with_terminal(pane, cx, |workspace, _, pane, cx| {
            let view = workspace
                .panes
                .terminal(pane)
                .ok_or_else(|| CommandError::unavailable("the terminal pane is gone"))?
                .view
                .clone();
            view.update(cx, |view, cx| view.copy_selection(cx));
            Ok(serde_json::Value::Null)
        })
    }

    fn paste(&self, pane: &str, cx: &mut App) -> Result<serde_json::Value, CommandError> {
        self.with_terminal(pane, cx, |workspace, _, pane, cx| {
            let view = workspace
                .panes
                .terminal(pane)
                .ok_or_else(|| CommandError::unavailable("the terminal pane is gone"))?
                .view
                .clone();
            view.update(cx, |view, cx| view.paste_from_clipboard(cx));
            Ok(serde_json::Value::Null)
        })
    }

    fn scroll_to_top(&self, pane: &str, cx: &mut App) -> Result<serde_json::Value, CommandError> {
        self.with_terminal(pane, cx, |workspace, _, pane, cx| {
            let view = workspace
                .panes
                .terminal(pane)
                .ok_or_else(|| CommandError::unavailable("the terminal pane is gone"))?;
            view.view.read(cx).scroll_to_top();
            Ok(serde_json::Value::Null)
        })
    }

    fn scroll_to_bottom(
        &self,
        pane: &str,
        cx: &mut App,
    ) -> Result<serde_json::Value, CommandError> {
        self.with_terminal(pane, cx, |workspace, _, pane, cx| {
            let view = workspace
                .panes
                .terminal(pane)
                .ok_or_else(|| CommandError::unavailable("the terminal pane is gone"))?;
            view.view.read(cx).snap_to_bottom();
            Ok(serde_json::Value::Null)
        })
    }

    fn reset(&self, pane: &str, cx: &mut App) -> Result<serde_json::Value, CommandError> {
        self.with_terminal(pane, cx, |workspace, _, pane, cx| {
            let view = workspace
                .panes
                .terminal(pane)
                .ok_or_else(|| CommandError::unavailable("the terminal pane is gone"))?;
            view.view.read(cx).reset();
            Ok(serde_json::Value::Null)
        })
    }

    fn scroll_page_up(&self, pane: &str, cx: &mut App) -> Result<serde_json::Value, CommandError> {
        self.scroll(pane, Scroll::PageUp, cx)
    }

    fn scroll_page_down(
        &self,
        pane: &str,
        cx: &mut App,
    ) -> Result<serde_json::Value, CommandError> {
        self.scroll(pane, Scroll::PageDown, cx)
    }

    fn scroll_line_up(&self, pane: &str, cx: &mut App) -> Result<serde_json::Value, CommandError> {
        self.scroll(pane, Scroll::Delta(1), cx)
    }

    fn scroll_line_down(
        &self,
        pane: &str,
        cx: &mut App,
    ) -> Result<serde_json::Value, CommandError> {
        self.scroll(pane, Scroll::Delta(-1), cx)
    }

    fn paste_text(&self, pane: &str, cx: &mut App) -> Result<serde_json::Value, CommandError> {
        self.with_terminal(pane, cx, |workspace, _, pane, cx| {
            let view = workspace
                .panes
                .terminal(pane)
                .ok_or_else(|| CommandError::unavailable("the terminal pane is gone"))?
                .view
                .clone();
            view.update(cx, |view, cx| view.paste_text(cx));
            Ok(serde_json::Value::Null)
        })
    }

    fn rename(
        &self,
        pane: &str,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<serde_json::Value, CommandError> {
        self.with_terminal_and_window(pane, window, cx, |workspace, tab, _, window, cx| {
            workspace.begin_tab_rename(tab, window, cx);
            Ok(serde_json::Value::Null)
        })
    }

    fn restart_shell(
        &self,
        pane: &str,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<serde_json::Value, CommandError> {
        self.with_terminal_and_window(pane, window, cx, |workspace, tab, pane, window, cx| {
            workspace.respawn_terminal_pane(tab, pane, window, cx);
            Ok(serde_json::Value::Null)
        })
    }

    fn take_resize_control(
        &self,
        pane: &str,
        cx: &mut App,
    ) -> Result<serde_json::Value, CommandError> {
        self.with_terminal(pane, cx, |workspace, _, pane, cx| {
            let view = workspace
                .panes
                .terminal(pane)
                .ok_or_else(|| CommandError::unavailable("the terminal pane is gone"))?;
            let result = view.view.read(cx).handle().request_host_resize_control();
            labonair_notifications::notify_err(
                "Could not take terminal resize control",
                result,
                cx,
            );
            Ok(serde_json::Value::Null)
        })
    }

    fn reconnect_to_host(
        &self,
        pane: &str,
        cx: &mut App,
    ) -> Result<serde_json::Value, CommandError> {
        self.with_terminal(pane, cx, |workspace, _, pane, cx| {
            let view = workspace
                .panes
                .terminal(pane)
                .ok_or_else(|| CommandError::unavailable("the terminal pane is gone"))?;
            let result = view.view.read(cx).handle().reattach();
            labonair_notifications::notify_err("Could not reattach the session", result, cx);
            Ok(serde_json::Value::Null)
        })
    }

    fn start_host_new_shell(
        &self,
        pane: &str,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<serde_json::Value, CommandError> {
        self.with_terminal_and_window(pane, window, cx, |workspace, _, pane, window, cx| {
            workspace.start_host_new_shell(Some(pane), window, cx);
            Ok(serde_json::Value::Null)
        })
    }

    fn kill_session(
        &self,
        pane: &str,
        actor: labonair_commands_core::Actor,
        force: bool,
        reply: labonair_commands::DecisionSender,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<serde_json::Value, CommandError> {
        self.with_terminal_and_window(pane, window, cx, |workspace, _, pane, window, cx| {
            workspace.kill_terminal_session(pane, actor, force, reply, window, cx)
        })
    }
}

impl TerminalAppHost for WorkspaceTerminalHost {
    fn quit_confirmation_prompt(&self, cx: &App) -> ConfirmationPrompt {
        let unsent = self.0.read(cx).unsent_remote_edits(cx);
        let body = if unsent.is_empty() {
            "Quitting stops every background session and exits Labonair.".to_string()
        } else {
            format!(
                "These remote files have changes the server has not received: {}. Quitting stops every background session and discards them.",
                unsent.join(", ")
            )
        };
        ConfirmationPrompt::new("Quit and stop all sessions?", body, "Quit and stop all")
    }

    fn quit_and_stop_all_sessions(
        &self,
        actor: labonair_commands_core::Actor,
        force: bool,
        reply: labonair_commands::DecisionSender,
        cx: &mut App,
    ) -> Result<serde_json::Value, CommandError> {
        self.0.update(cx, |workspace, cx| {
            workspace.quit_stop_all_sessions_command(actor, force, reply, cx)
        })
    }

    fn restart_background_host(
        &self,
        actor: labonair_commands_core::Actor,
        force: bool,
        cx: &mut App,
    ) -> Task<labonair_commands_core::CommandResult> {
        self.0.update(cx, |workspace, cx| {
            workspace.restart_background_host_command(actor, force, cx)
        })
    }

    fn show_host_log(
        &self,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<serde_json::Value, CommandError> {
        self.0
            .update(cx, |workspace, cx| workspace.show_host_log(window, cx));
        Ok(serde_json::Value::Null)
    }

    fn start_background_host(&self, cx: &mut App) {
        self.0
            .update(cx, |workspace, cx| workspace.start_host_command(cx));
    }

    fn show_host_status(&self, cx: &mut App) {
        self.0
            .update(cx, |workspace, cx| workspace.show_host_status(cx));
    }

    fn remove_exited_background_sessions(&self, cx: &mut App) {
        self.0.update(cx, |workspace, cx| {
            workspace.remove_exited_background_sessions(cx)
        });
    }

    fn open_background_session(
        &self,
        session: u64,
        window: &mut Window,
        cx: &mut App,
    ) -> gpui::Task<labonair_commands_core::CommandResult> {
        self.0.update(cx, |workspace, cx| {
            workspace.open_background_session_command(session, window, cx)
        })
    }

    fn kill_background_session(
        &self,
        session: u64,
        actor: labonair_commands_core::Actor,
        force: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> gpui::Task<labonair_commands_core::CommandResult> {
        self.0.update(cx, |workspace, cx| {
            workspace.kill_background_session_command(session, actor, force, window, cx)
        })
    }

    fn list_resume_reports(&self, cx: &mut App) -> Task<Result<Vec<ResumeReportRecord>, String>> {
        let control = self
            .0
            .update(cx, |_, cx| crate::host_sessions::host_control(cx));
        cx.spawn(async move |_| {
            let sessions = control.list().await?;
            let mut rows = Vec::new();
            for session in sessions.into_iter().filter(|session| !session.exited) {
                let reports = control.list_program_resume_reports(session.id).await?;
                rows.extend(reports.into_iter().map(|report| ResumeReportRecord {
                    session: session.id,
                    pane: session.pane_tag.clone(),
                    report,
                }));
            }
            Ok(rows)
        })
    }

    fn clear_resume_report(
        &self,
        session: u64,
        owner_pid: u32,
        cx: &mut App,
    ) -> Task<Result<(), String>> {
        let control = self
            .0
            .update(cx, |_, cx| crate::host_sessions::host_control(cx));
        cx.spawn(async move |_| {
            control
                .clear_program_resume_report(session, owner_pid)
                .await
        })
    }
}

/// Adapt Workspace's pane operations to the terminal command contract.
pub fn terminal_host(workspace: &Entity<Workspace>) -> Rc<dyn TerminalHost> {
    Rc::new(WorkspaceTerminalHost(workspace.clone()))
}

pub fn terminal_app_host(workspace: &Entity<Workspace>) -> Rc<dyn TerminalAppHost> {
    Rc::new(WorkspaceTerminalHost(workspace.clone()))
}

/// Row actions owned by the Workspace capability.
#[derive(Clone, Debug, PartialEq, Eq)]
enum WorkspaceSubmenuCommand {
    SwitchTab(String),
    ShowStatusItem(String),
    SwitchSpace(String),
    JoinSpace(String),
}

impl WorkspaceSubmenuCommand {
    fn into_submenu(self) -> SubmenuAction {
        match self {
            Self::SwitchTab(tab) => SubmenuAction::Run {
                id: CommandId::new("tab::Select"),
                args: serde_json::json!({"id": tab}),
                target: labonair_commands_core::CommandTarget::default(),
            },
            Self::ShowStatusItem(item) => SubmenuAction::Run {
                id: CommandId::new("view::ShowStatusBarItem"),
                args: serde_json::json!({"item": item}),
                target: labonair_commands_core::CommandTarget::default(),
            },
            Self::SwitchSpace(space) => SubmenuAction::Run {
                id: command_ids::SPACE_SWITCH,
                args: serde_json::json!({"space": space}),
                target: labonair_commands_core::CommandTarget::default(),
            },
            Self::JoinSpace(space) => SubmenuAction::Run {
                id: command_ids::SPACE_JOIN,
                args: serde_json::json!({"space": space}),
                target: labonair_commands_core::CommandTarget::default(),
            },
        }
    }
}

/// Build the workspace-owned open-tab snapshot without exposing workspace
/// entities to the palette UI.
pub fn tabs_submenu(rows: impl IntoIterator<Item = (String, String, String)>) -> SubmenuSnapshot {
    SubmenuSnapshot {
        descriptor: SubmenuDescriptor::new("tabs", "Open Tabs", CommandSubmenu::Tabs)
            .with_icon(CommandIcon::Terminal)
            .with_placeholder("Search open tabs\u{2026}")
            .with_empty_hint("No tabs open")
            .with_count_label("open"),
        items: rows
            .into_iter()
            .map(|(id, title, kind)| {
                SubmenuItem::new(
                    id.to_string(),
                    title,
                    WorkspaceSubmenuCommand::SwitchTab(id.clone()).into_submenu(),
                )
                .with_subtitle(kind)
            })
            .collect(),
    }
}

/// One Space of the Spaces pickers, built by `Workspace::space_rows`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpaceRow {
    pub id: u64,
    pub public_id: String,
    pub name: String,
    pub loaded: bool,
    pub active: bool,
    pub tabs: usize,
    /// Windows currently in the Space.
    pub participants: u32,
    /// Offered by `Space: Join` (unjoined, or taken over by another window).
    pub joinable: bool,
}

/// `3 tabs · 2 open` (+ `not joined`): the occupancy of a Space (U-05).
fn space_subtitle(row: &SpaceRow) -> String {
    let tabs = if row.tabs == 1 {
        "1 tab".to_string()
    } else {
        format!("{} tabs", row.tabs)
    };
    let mut parts = vec![tabs];
    if row.participants > 0 {
        parts.push(format!("{} open", row.participants));
    }
    if !row.loaded {
        parts.push("not joined".to_string());
    }
    parts.join(" \u{b7} ")
}

fn space_items(
    rows: &[SpaceRow],
    keep: impl Fn(&SpaceRow) -> bool,
    action: fn(String) -> WorkspaceSubmenuCommand,
) -> Vec<SubmenuItem> {
    rows.iter()
        .filter(|row| keep(row))
        .map(|row| {
            SubmenuItem::new(
                row.id.to_string(),
                row.name.clone(),
                action(row.public_id.clone()).into_submenu(),
            )
            .with_subtitle(space_subtitle(row))
            .active(row.active)
        })
        .collect()
}

/// `Space: Switch…`: every Space, the current one marked.
pub fn spaces_switch_submenu(rows: &[SpaceRow]) -> SubmenuSnapshot {
    SubmenuSnapshot {
        descriptor: SubmenuDescriptor::new(
            "spaces-switch",
            "Spaces",
            command_ids::SPACES_SWITCH_PAGE,
        )
        .with_icon(CommandIcon::Folder)
        .with_placeholder("Search spaces\u{2026}")
        .with_empty_hint("No spaces")
        .with_count_label("spaces"),
        items: space_items(rows, |_| true, WorkspaceSubmenuCommand::SwitchSpace),
    }
}

/// `Space: Join…`: Spaces this window has not joined (or lost to another
/// window); joining takes the explicit join path.
pub fn spaces_join_submenu(rows: &[SpaceRow]) -> SubmenuSnapshot {
    SubmenuSnapshot {
        descriptor: SubmenuDescriptor::new(
            "spaces-join",
            "Join Space",
            command_ids::SPACES_JOIN_PAGE,
        )
        .with_icon(CommandIcon::Folder)
        .with_placeholder("Search spaces to join\u{2026}")
        .with_empty_hint("No spaces to join"),
        items: space_items(rows, |row| row.joinable, WorkspaceSubmenuCommand::JoinSpace),
    }
}

pub fn hidden_status_items_submenu(
    rows: impl IntoIterator<Item = (String, String)>,
) -> SubmenuSnapshot {
    SubmenuSnapshot {
        descriptor: SubmenuDescriptor::new(
            "status-bar-hidden",
            "Hidden Status Bar Items",
            CommandSubmenu::StatusBarHidden,
        )
        .with_icon(CommandIcon::Eye)
        .with_placeholder("Search hidden items\u{2026}")
        .with_empty_hint("No hidden status-bar items"),
        items: rows
            .into_iter()
            .map(|(id, title)| {
                SubmenuItem::new(
                    id.clone(),
                    title,
                    WorkspaceSubmenuCommand::ShowStatusItem(id).into_submenu(),
                )
            })
            .collect(),
    }
}

/// User-facing labels for the workspace status-bar registry.
pub fn status_item_label(id: &str) -> &'static str {
    match id {
        "dock-buttons-left" => "Left Dock Buttons",
        "dock-buttons-right" => "Right Dock Buttons",
        "dock-buttons-bottom" => "Bottom Dock Buttons",
        "notifications" => "Notifications",
        "cwd" => "CWD Breadcrumb",
        "cursor-position" => "Cursor Position",
        "editor-status" => "Editor Status",
        "preview-url" => "Preview URL",
        "updater" => "Updater",
        "transfers" => "Transfers",
        "host-status" => "Session Host",
        _ => "Status Bar Item",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use labonair_commands_core::CommandDescriptor;

    #[test]
    fn workspace_surface_commands_include_project_lifecycle() {
        assert!(crate::surface_commands::command_descriptors()
            .iter()
            .any(|command| command.id == command_ids::OPEN_PROJECT));
    }

    #[test]
    fn user_force_does_not_skip_forward_delete_confirmation() {
        assert_eq!(
            forward_delete_flow(Actor::User, true),
            ForwardDeleteFlow::AskUser
        );
        assert_eq!(
            forward_delete_flow(Actor::Automation, false),
            ForwardDeleteFlow::RequireAutomationForce
        );
        assert_eq!(
            forward_delete_flow(Actor::Automation, true),
            ForwardDeleteFlow::Delete
        );
    }

    #[test]
    fn workspace_split_commands_expose_all_four_directions() {
        let commands = crate::pane_commands::command_descriptors();
        let primary = if cfg!(target_os = "macos") {
            "cmd-k"
        } else {
            "ctrl-k"
        };
        for (id, title, binding, context) in [
            (
                command_ids::PANE_SPLIT_LEFT,
                "Split Pane Left",
                format!("{primary} h"),
                CommandContext::Pane,
            ),
            (
                command_ids::PANE_SPLIT_RIGHT,
                "Split Pane Right",
                format!("{primary} l"),
                CommandContext::Pane,
            ),
            (
                command_ids::PANE_SPLIT_RIGHT,
                "Split Pane Right",
                "cmd-d".to_string(),
                CommandContext::Terminal,
            ),
            (
                command_ids::PANE_SPLIT_UP,
                "Split Pane Up",
                format!("{primary} k"),
                CommandContext::Pane,
            ),
            (
                command_ids::PANE_SPLIT_DOWN,
                "Split Pane Down",
                format!("{primary} j"),
                CommandContext::Pane,
            ),
            (
                command_ids::PANE_SPLIT_DOWN,
                "Split Pane Down",
                "cmd-shift-d".to_string(),
                CommandContext::Terminal,
            ),
        ] {
            let command = commands
                .iter()
                .find(|command| command.id == id)
                .expect("workspace split descriptor");
            assert_eq!(command.title, title);
            assert!(!command.contexts.is_empty());
            assert!(command.contexts.contains(&CommandContext::Editor));
            assert!(command.contexts.contains(&CommandContext::Terminal));
            assert!(command.default_bindings.iter().any(|candidate| {
                candidate.keystrokes == binding && candidate.context == Some(context)
            }));
        }
        let reset = crate::pane_commands::command_descriptors();
        let reset = reset
            .iter()
            .find(|command| command.id == command_ids::PANE_RESET_SIZES)
            .expect("reset pane sizes descriptor");
        assert_eq!(reset.title, "Reset Pane Sizes");
        assert!(reset.contexts.contains(&CommandContext::Preview));
        assert!(reset.default_bindings.is_empty());
    }

    #[test]
    fn image_viewer_commands_have_preview_scoped_default_bindings() {
        let commands = crate::tab_commands::command_descriptors();
        for (id, binding) in [
            (command_ids::PREVIEW_IMAGE_ZOOM_IN, "cmd-="),
            (command_ids::PREVIEW_IMAGE_ZOOM_IN, "cmd-+"),
            (command_ids::PREVIEW_IMAGE_ZOOM_OUT, "cmd--"),
            (command_ids::PREVIEW_IMAGE_RESET_ZOOM, "cmd-0"),
            (command_ids::PREVIEW_IMAGE_ZOOM_TO_ACTUAL_SIZE, "cmd-1"),
            (command_ids::PREVIEW_IMAGE_ZOOM_TO_FIT, "cmd-shift-0"),
        ] {
            let descriptor = commands
                .iter()
                .find(|descriptor| descriptor.id == id)
                .expect("image viewer action descriptor");
            assert_eq!(descriptor.contexts, vec![CommandContext::Preview]);
            assert!(descriptor.default_bindings.iter().any(|candidate| {
                candidate.keystrokes == binding
                    && candidate.context == Some(CommandContext::Preview)
            }));
            assert!(!descriptor.is_available_in(Some(CommandContext::Editor)));
        }
    }

    #[test]
    fn file_compare_commands_are_editor_scoped() {
        let commands = crate::git_diff_commands::command_descriptors();
        for id in [
            CommandId::new("editor::SelectForCompare"),
            CommandId::new("editor::CompareWithSelected"),
            CommandId::new("editor::DiffClipboardWithSelection"),
            CommandId::new("git::OpenFileDiff"),
        ] {
            let descriptor = commands
                .iter()
                .find(|descriptor| descriptor.id == id)
                .expect("compare command descriptor");
            assert_eq!(descriptor.contexts, vec![CommandContext::Editor]);
        }
    }

    #[test]
    fn diff_commands_are_scoped_to_the_diff_context() {
        let commands = crate::git_diff_commands::command_descriptors();
        for (id, binding) in [
            (CommandId::new("editor::GoToHunk"), Some("cmd-f8")),
            (
                CommandId::new("editor::GoToPreviousHunk"),
                Some("cmd-shift-f8"),
            ),
            (CommandId::new("git::ToggleStaged"), Some("cmd-alt-y")),
            (CommandId::new("git::StageAndNext"), Some("cmd-y")),
            (CommandId::new("git::UnstageAndNext"), None),
            (CommandId::new("editor::ToggleSplitDiff"), None),
        ] {
            let descriptor = commands
                .iter()
                .find(|descriptor| descriptor.id == id)
                .expect("diff command descriptor");
            assert_eq!(descriptor.contexts, vec![CommandContext::Diff]);
            assert!(!descriptor.is_available_in(Some(CommandContext::Editor)));
            if let Some(binding) = binding {
                assert!(descriptor.default_bindings.iter().any(|candidate| {
                    candidate.keystrokes == binding
                        && candidate.context == Some(CommandContext::Diff)
                }));
            }
        }
        for (descriptor, binding) in [
            (
                labonair_git::command_provider::stage_all_descriptor(),
                "cmd-ctrl-y",
            ),
            (
                labonair_git::command_provider::unstage_all_descriptor(),
                "cmd-ctrl-shift-y",
            ),
        ] {
            assert!(descriptor.default_bindings.iter().any(|candidate| {
                candidate.keystrokes == binding && candidate.context == Some(CommandContext::Diff)
            }));
        }
    }

    #[test]
    fn editor_command_inventory_is_unique_and_descriptor_backed() {
        let ids = labonair_editor::command_provider::EXECUTABLE_EDITOR_COMMAND_IDS;
        let mut unique = ids.to_vec();
        unique.sort_by_key(|id| format!("{id:?}"));
        unique.dedup();
        assert_eq!(unique.len(), ids.len());

        let descriptors = labonair_editor::command_provider::EditorCommandProvider.commands();
        assert!(ids
            .iter()
            .all(|id| descriptors.iter().any(|descriptor| descriptor.id == *id)));
    }

    #[test]
    fn open_file_is_registered_once_from_the_editor_descriptor() {
        let open_file = labonair_editor::command_provider::open_file_descriptor();
        let registered: Vec<_> = crate::surface_commands::command_descriptors()
            .into_iter()
            .filter(|command| command.id == open_file.id)
            .collect();
        assert_eq!(registered.len(), 1);
        assert_eq!(registered[0].title, open_file.title);
    }

    fn row(id: u64, loaded: bool, active: bool, participants: u32, joinable: bool) -> SpaceRow {
        SpaceRow {
            id,
            public_id: format!("space:{id}"),
            name: format!("Space {id}"),
            loaded,
            active,
            tabs: 3,
            participants,
            joinable,
        }
    }

    #[test]
    fn space_and_session_ids_conform_and_are_registered() {
        let commands: Vec<CommandDescriptor> = crate::space_commands::command_descriptors()
            .into_iter()
            .chain(crate::close_commands::command_descriptors())
            .collect();
        for (id, ns) in [
            (command_ids::SPACE_NEW, "space"),
            (command_ids::SPACE_SWITCH, "space"),
            (command_ids::SPACE_JOIN, "space"),
            (command_ids::SPACE_RENAME, "space"),
            (command_ids::SPACE_REORDER, "space"),
            (command_ids::SPACE_CLOSE, "space"),
            (command_ids::SESSION_SAVE_NOW, "session"),
            (command_ids::TOGGLE_SESSION_RESTORE, "workspace"),
        ] {
            let (n, action) = id
                .action_name()
                .split_once("::")
                .expect("namespace::Action");
            assert_eq!(n, ns);
            assert!(action.starts_with(|c: char| c.is_ascii_uppercase()));
            assert!(action.chars().all(|c| c.is_ascii_alphanumeric()));
            let d = commands.iter().find(|d| d.id == id).expect("descriptor");
            assert_eq!(
                d.section,
                if ns == "workspace" {
                    "Settings"
                } else {
                    "Workspace"
                }
            );
            assert!(d.contexts.is_empty(), "{id} is global");
        }
    }

    #[test]
    fn spaces_submenus_show_occupancy_and_filter_joinable() {
        let rows = [
            row(1, true, true, 1, false),
            row(2, false, false, 2, true),
            row(3, true, false, 0, false),
        ];
        let switch = spaces_switch_submenu(&rows);
        assert_eq!(switch.items.len(), 3);
        assert!(switch.items[0].active);
        assert_eq!(
            switch.items[0].subtitle.as_deref(),
            Some("3 tabs \u{b7} 1 open")
        );
        assert_eq!(
            switch.items[1].subtitle.as_deref(),
            Some("3 tabs \u{b7} 2 open \u{b7} not joined")
        );
        assert_eq!(switch.items[2].subtitle.as_deref(), Some("3 tabs"));
        assert_eq!(
            switch.items[1].action,
            WorkspaceSubmenuCommand::SwitchSpace("space:2".into()).into_submenu()
        );

        let join = spaces_join_submenu(&rows);
        assert_eq!(join.items.len(), 1);
        assert_eq!(
            join.items[0].action,
            WorkspaceSubmenuCommand::JoinSpace("space:2".into()).into_submenu()
        );
    }

    #[test]
    fn space_actions_round_trip() {
        assert_eq!(
            WorkspaceSubmenuCommand::SwitchSpace("space:7".into()).into_submenu(),
            SubmenuAction::Run {
                id: command_ids::SPACE_SWITCH,
                args: serde_json::json!({"space": "space:7"}),
                target: labonair_commands_core::CommandTarget::default(),
            }
        );
    }
}
