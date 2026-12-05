// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Startup wiring for [`AppShell`] — extracted from `AppShell::new` in T17-006.
//!
//! [`bootstrap`] builds every child entity (workspace, panels, palette,
//! updater, docks, status bar, modal layer, titlebar), runs the
//! ordered startup sequence (MCP-prefs hydrate → session snapshot → theme
//! preference → `apply_prefs_to_theme` → keybinds → settings deps → updater
//! check) and sets up the reactive edges that used to be a dozen
//! `cx.observe(&x, |_,_,cx| cx.notify())` lines plus the per-frame
//! `drain_pending_*` / `sync_live_bridge` calls.
//!
//! Ordering is load-bearing (see the task `## Warnungen`): MCP port before MCP
//! enable, theme preference before the first render, session snapshot before
//! the default tabs.

use std::{rc::Rc, sync::Arc};

use gpui::{App, AppContext, Context, Entity, PathPromptOptions, Window, WindowBounds};
use labonair_hosts_ui::{ForwardAction, HostManagerEvent, HostManagerView};
use labonair_mcp_core::{
    preferences::McpPreferences, McpEventSource, McpSessionAccessService, McpTabOperationService,
};
use labonair_mcp_server::contract::{McpEventSourceAdapter, McpSessionAccessAdapter};
use labonair_mcp_server::{
    mcp_set_auto_revoke_minutes, mcp_set_enabled, mcp_set_max_command_timeout_secs, mcp_set_port,
};
use labonair_notifications::{notification_center, Notification, NotificationCenter};
use labonair_sftp::{SftpBrowserService, SftpSessionService};
use labonair_ssh::{
    SshConfigService, SshConnectionService, SshConnectionTester, SshEventSource, SshForwardService,
    SshPtyService, SshRemoteCommandService, SshRemoteFileService,
};
use labonair_terminal::TerminalRegistry;
use labonair_transfers::{TransferEventSource, TransferService};
use labonair_transfers_ui::{TransferUiEvent, TransfersView};
use tokio::runtime::Handle as TokioHandle;

use labonair_command_palette::{CommandPalette, CommandSubmenu, PaletteEvent};
use labonair_panel_explorer::{ExplorerEvent, ExplorerView};
use labonair_panel_git_graph::GitGraphView;
use labonair_panel_scm::{GitPanelView, ScmEvent};
use labonair_panel_snippets::SnippetsView;
use labonair_settings::{
    flush_user_settings_writes, GeneralSettings, Settings as _, WorkspaceSettings,
};
use labonair_settings_ui::set_settings_deps;
use labonair_workspace::agent_access::AgentAccessStore;
use labonair_workspace::live_bridge::{LiveSnapshot, WorkspaceLiveBridge};
use labonair_workspace::modal_layer::ModalLayer;
use labonair_workspace::status_bar::StatusBar;

use crate::app_shell::{AppShell, ShellPanels};
use crate::composition::AppComposition;
use crate::local_terminal_access::TerminalRegistryAccess;
use crate::settings_services::settings_services;
use crate::status_items::register_builtin_status_items;
use crate::theme::ThemeStore;
use crate::titlebar::{Titlebar, TitlebarEvent};
use crate::updater::UpdaterView;
use crate::window_state;
use crate::workspace::{Workspace, WorkspaceEvent};
use labonair_background::BackgroundStore;

/// How often the AI live-bridge command queue is drained on the main thread.
/// The queue is only ever fed by AI agent tool calls (seconds apart), so this
/// replaces the former per-frame drain with a light background poll — the same
/// idiom `Workspace` uses for its SSH / transfer event bridges.
const LIVE_DRAIN_INTERVAL: std::time::Duration = std::time::Duration::from_millis(120);

enum ControlAction {
    Run {
        command: String,
        args: serde_json::Value,
        target: labonair_command_palette_core::CommandTarget,
    },
    RunLua {
        command: String,
        args: serde_json::Value,
        target: labonair_command_palette_core::CommandTarget,
    },
    List(&'static str),
    ConfigCheck,
    ReloadConfig,
}

struct ControlCommandRequest {
    action: ControlAction,
    reply: tokio::sync::oneshot::Sender<Result<serde_json::Value, labonair_control::ErrorObject>>,
}

/// Internal owner-routed command client used by the trusted Lua worker.
#[derive(Clone)]
pub struct ScriptCommandClient {
    commands: tokio::sync::mpsc::Sender<ControlCommandRequest>,
}

impl gpui::Global for ScriptCommandClient {}

impl ScriptCommandClient {
    pub async fn invoke(
        &self,
        command: String,
        args: serde_json::Value,
        target: labonair_command_palette_core::CommandTarget,
    ) -> Result<serde_json::Value, labonair_control::ErrorObject> {
        send_control_action(
            &self.commands,
            ControlAction::RunLua {
                command,
                args,
                target,
            },
        )
        .await
    }

    pub async fn list(
        &self,
        kind: &'static str,
    ) -> Result<serde_json::Value, labonair_control::ErrorObject> {
        send_control_action(&self.commands, ControlAction::List(kind)).await
    }
}

pub fn script_command_client(cx: &gpui::App) -> Option<ScriptCommandClient> {
    cx.try_global::<ScriptCommandClient>().cloned()
}

async fn send_control_action(
    sender: &tokio::sync::mpsc::Sender<ControlCommandRequest>,
    action: ControlAction,
) -> Result<serde_json::Value, labonair_control::ErrorObject> {
    let (reply, result) = tokio::sync::oneshot::channel();
    sender
        .send(ControlCommandRequest { action, reply })
        .await
        .map_err(|_| labonair_control::ErrorObject {
            code: "unavailable".into(),
            message: "the app command dispatcher is unavailable".into(),
            data: None,
        })?;
    result.await.map_err(|_| labonair_control::ErrorObject {
        code: "unavailable".into(),
        message: "the app closed before the request completed".into(),
        data: None,
    })?
}

fn control_command_descriptors(
    commands: &crate::commands::CommandDispatcher,
    cx: &App,
) -> Vec<serde_json::Value> {
    commands
        .with_runtime(cx)
        .descriptors()
        .into_iter()
        .map(|descriptor| {
            serde_json::json!({
                "command": descriptor.id.action_name(),
                "title": descriptor.title,
                "section": descriptor.section,
                "contexts": descriptor.contexts.iter().map(|context| format!("{context:?}")).collect::<Vec<_>>(),
                "args": descriptor.args.to_json_schema(),
                "palette": descriptor.appears_in_palette()
            })
        })
        .collect()
}

fn control_keybindings(
    commands: &crate::commands::CommandDispatcher,
    cx: &App,
) -> Vec<serde_json::Value> {
    let commands = commands.with_runtime(cx);
    crate::keymap_loader::effective_bindings_for_app(&commands, cx)
        .into_iter()
        .map(|binding| {
            serde_json::json!({
                "keystrokes": binding.keystrokes,
                "command": binding.action,
                "args": binding.params,
                "argument": binding.arg,
                "context": binding.context,
                "mode": binding.mode,
                "exclusive": binding.exclusive,
                "source": format!("{:?}", binding.source)
            })
        })
        .collect()
}

fn control_target(
    params: &serde_json::Value,
) -> Result<labonair_command_palette_core::CommandTarget, labonair_control::ErrorObject> {
    let target_value = params
        .get("target")
        .cloned()
        .unwrap_or_else(|| serde_json::json!({}));
    if !target_value.is_object() {
        return Err(labonair_control::ErrorObject {
            code: "invalid_params".into(),
            message: "`target` must be an object".into(),
            data: None,
        });
    }
    if target_value.as_object().is_some_and(|target| {
        target
            .keys()
            .any(|key| !["space", "tab", "pane"].contains(&key.as_str()))
    }) {
        return Err(labonair_control::ErrorObject {
            code: "invalid_params".into(),
            message: "target accepts only `space`, `tab`, and `pane`".into(),
            data: None,
        });
    }
    let target_field = |key: &str| -> Result<Option<String>, labonair_control::ErrorObject> {
        match target_value.get(key) {
            None => Ok(None),
            Some(serde_json::Value::String(value)) => Ok(Some(value.clone())),
            Some(_) => Err(labonair_control::ErrorObject {
                code: "invalid_params".into(),
                message: format!("target `{key}` must be a string"),
                data: None,
            }),
        }
    };
    Ok(labonair_command_palette_core::CommandTarget {
        space: target_field("space")?,
        tab: target_field("tab")?,
        pane: target_field("pane")?,
    })
}

fn reject_unknown_params(
    params: &serde_json::Value,
    allowed: &[&str],
) -> Result<(), labonair_control::ErrorObject> {
    if params
        .as_object()
        .is_some_and(|object| object.keys().any(|key| !allowed.contains(&key.as_str())))
    {
        return Err(labonair_control::ErrorObject {
            code: "invalid_params".into(),
            message: format!("parameters accept only: {}", allowed.join(", ")),
            data: None,
        });
    }
    Ok(())
}

fn control_service(
    events: labonair_automation_core::EventHub,
    commands: tokio::sync::mpsc::Sender<ControlCommandRequest>,
    command_descriptors: Vec<serde_json::Value>,
    keybindings: Vec<serde_json::Value>,
) -> labonair_control::ControlService {
    let service = labonair_control::ControlService::new(events.clone());
    let list_commands = labonair_control::MethodDescriptor {
        name: "command.list".into(),
        description: "List registered commands and their argument schemas".into(),
        params_schema: serde_json::json!({"type": "object", "additionalProperties": false}),
        result_schema: serde_json::json!({"type": "array", "items": {"type": "object"}}),
        example: serde_json::json!({}),
    };
    let descriptors = command_descriptors.clone();
    if let Err(error) = service.register(list_commands, move |_| {
        let descriptors = descriptors.clone();
        async move { Ok(serde_json::Value::Array(descriptors)) }
    }) {
        tracing::error!(%error, "could not register control command listing");
    }
    let wait_descriptor = labonair_control::MethodDescriptor {
        name: "wait".into(),
        description: "Wait for a terminal command to finish or its shell to exit".into(),
        params_schema: serde_json::json!({"type":"object","required":["target"],"properties":{"target":{"type":"object","required":["pane"],"properties":{"pane":{"type":"string"},"space":{"type":"string"}},"additionalProperties":false},"timeoutMs":{"type":"integer","minimum":1,"maximum":86400000}},"additionalProperties":false}),
        result_schema: serde_json::json!({"type":"object","properties":{"event":{"type":"object"}}}),
        example: serde_json::json!({"target":{"pane":"pane:abcd1234"},"timeoutMs":30000}),
    };
    let wait_events = events.clone();
    let wait_commands = commands.clone();
    if let Err(error) = service.register(wait_descriptor, move |params| {
        let events = wait_events.clone();
        let commands = wait_commands.clone();
        async move {
            reject_unknown_params(&params, &["target", "timeoutMs"])?;
            let target = control_target(&params)?;
            let Some(selector) = target.pane.as_deref().filter(|_| target.tab.is_none()) else {
                return Err(labonair_control::ErrorObject { code:"invalid_params".into(), message:"wait requires target.pane and does not accept target.tab".into(), data:None });
            };
            let pane_list = send_control_action(&commands, ControlAction::List("pane.list")).await?;
            let rows = pane_list.as_array().ok_or_else(|| labonair_control::ErrorObject { code:"internal_error".into(), message:"pane list returned an invalid response".into(), data:None })?;
            let space_id = if let Some(space) = target.space.as_deref() {
                let spaces = send_control_action(&commands, ControlAction::List("space.list")).await?;
                let spaces = spaces.as_array().ok_or_else(|| labonair_control::ErrorObject { code:"internal_error".into(), message:"space list returned an invalid response".into(), data:None })?;
                let matches = spaces.iter().filter(|row| {
                    row.get("id").and_then(serde_json::Value::as_str).is_some_and(|id| id.eq_ignore_ascii_case(space))
                        || row.get("name").and_then(serde_json::Value::as_str).is_some_and(|name| name.eq_ignore_ascii_case(space))
                }).collect::<Vec<_>>();
                match matches.as_slice() {
                    [row] => row.get("id").and_then(serde_json::Value::as_str).map(str::to_owned),
                    [] => return Err(labonair_control::ErrorObject { code:"no_target".into(), message:format!("no Space matches `{space}`"), data:None }),
                    rows => return Err(labonair_control::ErrorObject { code:"ambiguous_target".into(), message:format!("Space target matches: {}", rows.iter().filter_map(|row| row.get("id").and_then(serde_json::Value::as_str)).collect::<Vec<_>>().join(", ")), data:None }),
                }
            } else { None };
            let candidates = rows.iter().filter(|row| space_id.as_ref().is_none_or(|space| row.get("space").and_then(serde_json::Value::as_str).is_some_and(|value| value.eq_ignore_ascii_case(space)))).collect::<Vec<_>>();
            let matches = if let Ok(position) = selector.parse::<usize>() {
                if position == 0 { Vec::new() } else { candidates.get(position - 1).copied().into_iter().collect() }
            } else {
                let selector_lower = selector.to_ascii_lowercase();
                candidates.into_iter().filter(|row| {
                    let id = row.get("id").and_then(serde_json::Value::as_str).unwrap_or_default();
                    let label = row.get("label").and_then(serde_json::Value::as_str).unwrap_or_default();
                    id.eq_ignore_ascii_case(selector)
                        || label.eq_ignore_ascii_case(selector)
                        || (selector.len() >= 4 && id.rsplit_once(':').is_some_and(|(_, suffix)| suffix.to_ascii_lowercase().ends_with(&selector_lower)))
                }).collect()
            };
            let pane = match matches.as_slice() {
                [row] => row.get("id").and_then(serde_json::Value::as_str).ok_or_else(|| labonair_control::ErrorObject { code:"internal_error".into(), message:"pane list omitted its id".into(), data:None })?.to_owned(),
                [] => return Err(labonair_control::ErrorObject { code:"no_target".into(), message:format!("no pane matches `{selector}`"), data:None }),
                rows => return Err(labonair_control::ErrorObject { code:"ambiguous_target".into(), message:format!("pane target matches: {}", rows.iter().filter_map(|row| row.get("id").and_then(serde_json::Value::as_str)).collect::<Vec<_>>().join(", ")), data:None }),
            };
            let timeout_ms = match params.get("timeoutMs") {
                None => 30_000,
                Some(value) => value.as_u64().filter(|value| (1..=86_400_000).contains(value)).ok_or_else(|| labonair_control::ErrorObject { code:"invalid_params".into(), message:"timeoutMs must be from 1 to 86400000".into(), data:None })?,
            };
            let subscription = events.subscribe(Some(["terminal.command_finished", "terminal.exited"]), 64).ok_or_else(|| labonair_control::ErrorObject { code:"internal_error".into(), message:"could not subscribe to terminal events".into(), data:None })?;
            let deadline = tokio::time::Instant::now() + std::time::Duration::from_millis(timeout_ms);
            loop {
                match subscription.try_recv() {
                    Ok(event) if event.identity.pane.as_deref() == Some(pane.as_str()) => return Ok(serde_json::json!({"event":event})),
                    Ok(_) => {},
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => return Err(labonair_control::ErrorObject { code:"internal_error".into(), message:"terminal event subscription closed".into(), data:None }),
                    Err(std::sync::mpsc::TryRecvError::Empty) => {},
                }
                if tokio::time::timeout_at(deadline, tokio::time::sleep(std::time::Duration::from_millis(20))).await.is_err() {
                    return Err(labonair_control::ErrorObject { code:"timeout".into(), message:"no terminal exit or command-finished event arrived before timeout; shell integration may be missing".into(), data:None });
                }
            }
        }
    }) {
        tracing::error!(%error, "could not register terminal wait method");
    }
    let resume_list_descriptor = labonair_control::MethodDescriptor {
        name: "resume.list".into(),
        description: "List stored program-resume reports without exposing arguments".into(),
        params_schema: serde_json::json!({"type":"object","additionalProperties":false}),
        result_schema: serde_json::json!({"type":"array","items":{"type":"object"}}),
        example: serde_json::json!({}),
    };
    let resume_host =
        labonair_terminal::HostControl::new(labonair_filesystem::paths::data_dir(), 5000);
    if let Err(error) = service.register(resume_list_descriptor, move |_| {
        let host = resume_host.clone();
        async move {
            let sessions = host
                .list()
                .await
                .map_err(|message| labonair_control::ErrorObject {
                    code: "host_error".into(),
                    message,
                    data: None,
                })?;
            let mut rows = Vec::new();
            for session in sessions {
                if session.exited {
                    continue;
                }
                let reports =
                    host.list_program_resume_reports(session.id)
                        .await
                        .map_err(|message| labonair_control::ErrorObject {
                            code: "host_error".into(),
                            message,
                            data: None,
                        })?;
                for report in reports {
                    let program = report
                        .argv
                        .as_ref()
                        .and_then(|argv| argv.first())
                        .cloned()
                        .unwrap_or_default();
                    rows.push(serde_json::json!({
                        "session": session.id,
                        "pane": session.pane_tag.clone(),
                        "ownerPid": report.pid,
                        "program": program,
                        "cwd": report.cwd,
                        "time": report.time,
                        "trusted": false,
                        "reason": "no_rule",
                    }));
                }
            }
            Ok(serde_json::Value::Array(rows))
        }
    }) {
        tracing::error!(%error, "could not register resume list method");
    }
    let resume_clear_descriptor = labonair_control::MethodDescriptor {
        name: "resume.clear".into(),
        description: "Delete a stored program-resume report by session and owner PID".into(),
        params_schema: serde_json::json!({"type":"object","required":["session","ownerPid"],"properties":{"session":{"type":"integer","minimum":1},"ownerPid":{"type":"integer","minimum":1,"maximum":4294967295u64}},"additionalProperties":false}),
        result_schema: serde_json::json!({"type":"object","properties":{"cleared":{"type":"boolean"}}}),
        example: serde_json::json!({"session":1,"ownerPid":12345}),
    };
    let resume_host =
        labonair_terminal::HostControl::new(labonair_filesystem::paths::data_dir(), 5000);
    if let Err(error) = service.register(resume_clear_descriptor, move |params| {
        let host = resume_host.clone();
        async move {
            reject_unknown_params(&params, &["session", "ownerPid"])?;
            let session = params
                .get("session")
                .and_then(serde_json::Value::as_u64)
                .filter(|id| *id > 0)
                .ok_or_else(|| labonair_control::ErrorObject {
                    code: "invalid_params".into(),
                    message: "session must be a positive integer".into(),
                    data: None,
                })?;
            let owner_pid = params
                .get("ownerPid")
                .and_then(serde_json::Value::as_u64)
                .and_then(|pid| u32::try_from(pid).ok())
                .filter(|pid| *pid > 0)
                .ok_or_else(|| labonair_control::ErrorObject {
                    code: "invalid_params".into(),
                    message: "ownerPid must be a positive 32-bit integer".into(),
                    data: None,
                })?;
            host.clear_program_resume_report(session, owner_pid)
                .await
                .map_err(|message| labonair_control::ErrorObject {
                    code: "host_error".into(),
                    message,
                    data: None,
                })?;
            Ok(serde_json::json!({"cleared":true}))
        }
    }) {
        tracing::error!(%error, "could not register resume clear method");
    }
    let list_keymap = labonair_control::MethodDescriptor {
        name: "keymap.list".into(),
        description: "List effective key bindings and their source layers".into(),
        params_schema: serde_json::json!({"type": "object", "additionalProperties": false}),
        result_schema: serde_json::json!({"type": "array", "items": {"type": "object"}}),
        example: serde_json::json!({}),
    };
    if let Err(error) = service.register(list_keymap, move |_| {
        let keybindings = keybindings.clone();
        async move { Ok(serde_json::Value::Array(keybindings)) }
    }) {
        tracing::error!(%error, "could not register control keymap listing");
    }
    let reload_descriptor = labonair_control::MethodDescriptor {
        name: "config.reload".into(),
        description: "Reload user settings and key bindings".into(),
        params_schema: serde_json::json!({"type": "object", "additionalProperties": false}),
        result_schema: serde_json::json!({"type": "object"}),
        example: serde_json::json!({}),
    };
    let sender = commands.clone();
    if let Err(error) = service.register(reload_descriptor, move |params| {
        let sender = sender.clone();
        async move {
            reject_unknown_params(&params, &[])?;
            send_control_action(&sender, ControlAction::ReloadConfig).await
        }
    }) {
        tracing::error!(%error, "could not register config reload method");
    }
    let check_descriptor = labonair_control::MethodDescriptor {
        name: "config.check".into(),
        description: "Report validation findings from the loaded user settings".into(),
        params_schema: serde_json::json!({"type": "object", "additionalProperties": false}),
        result_schema: serde_json::json!({
            "type": "object",
            "properties": {"valid": {"type": "boolean"}, "errors": {"type": "array"}, "warnings": {"type": "array"}}
        }),
        example: serde_json::json!({}),
    };
    let sender = commands.clone();
    if let Err(error) = service.register(check_descriptor, move |params| {
        let sender = sender.clone();
        async move {
            reject_unknown_params(&params, &[])?;
            send_control_action(&sender, ControlAction::ConfigCheck).await
        }
    }) {
        tracing::error!(%error, "could not register config check method");
    }
    let pane_get = labonair_control::MethodDescriptor {
        name: "pane.get".into(),
        description: "Get metadata for one pane".into(),
        params_schema: serde_json::json!({"type":"object","required":["target"],"properties":{"target":{"type":"object"}},"additionalProperties":false}),
        result_schema: serde_json::json!({"type":"object"}),
        example: serde_json::json!({"target":{"pane":"watch"}}),
    };
    let sender = commands.clone();
    if let Err(error) = service.register(pane_get, move |params| {
        let sender = sender.clone();
        async move {
            reject_unknown_params(&params, &["target"])?;
            let target = control_target(&params)?;
            if target.pane.is_none() || target.tab.is_some() {
                return Err(labonair_control::ErrorObject {
                    code: "invalid_params".into(),
                    message: "pane.get requires target.pane".into(),
                    data: None,
                });
            }
            send_control_action(
                &sender,
                ControlAction::Run {
                    command: "pane::Get".into(),
                    args: serde_json::json!({}),
                    target,
                },
            )
            .await
        }
    }) {
        tracing::error!(%error, "could not register pane.get method");
    }
    for (method, description, args_schema, example) in [
        (
            "pane.split",
            "Split one pane",
            serde_json::json!({"direction":{"enum":["left","right","up","down"]},"ratio":{"type":"number","exclusiveMinimum":0,"maximum":0.9}}),
            serde_json::json!({"target":{"pane":"editor"},"direction":"right"}),
        ),
        (
            "pane.resize",
            "Resize a pane divider",
            serde_json::json!({"direction":{"enum":["left","right","up","down"]},"amount":{"type":"number","exclusiveMinimum":0,"maximum":1}}),
            serde_json::json!({"target":{"pane":"editor"},"direction":"right","amount":0.1}),
        ),
        (
            "pane.set_label",
            "Set or clear a pane label",
            serde_json::json!({"label":{"type":"string","maxLength":128}}),
            serde_json::json!({"target":{"pane":"editor"},"label":"build"}),
        ),
        (
            "pane.send_text",
            "Write text to a terminal pane",
            serde_json::json!({"text":{"type":"string","maxLength":65536}}),
            serde_json::json!({"target":{"pane":"editor"},"text":"cargo test\\n"}),
        ),
        (
            "pane.send_key",
            "Send a key to a terminal pane",
            serde_json::json!({"key":{"type":"string","maxLength":32}}),
            serde_json::json!({"target":{"pane":"editor"},"key":"ctrl-c"}),
        ),
    ] {
        let mut properties = args_schema.as_object().cloned().unwrap_or_default();
        properties.insert("target".into(), serde_json::json!({"type":"object"}));
        let descriptor = labonair_control::MethodDescriptor {
            name: method.into(),
            description: description.into(),
            params_schema: serde_json::json!({"type":"object","required":["target"],"properties":properties,"additionalProperties":false}),
            result_schema: serde_json::json!({}),
            example,
        };
        let sender = commands.clone();
        if let Err(error) = service.register(descriptor, move |params| {
            let sender = sender.clone();
            async move {
                let allowed: &[&str] = match method {
                    "pane.split" | "pane.resize" => &["target", "direction", "ratio", "amount"],
                    "pane.set_label" => &["target", "label"],
                    "pane.send_text" => &["target", "text"],
                    _ => &["target", "key"],
                };
                reject_unknown_params(&params, allowed)?;
                let target = control_target(&params)?;
                if target.pane.is_none() || target.tab.is_some() {
                    return Err(labonair_control::ErrorObject {
                        code: "invalid_params".into(),
                        message: format!("{method} requires target.pane"),
                        data: None,
                    });
                }
                let direction = params.get("direction").and_then(serde_json::Value::as_str);
                let command = match method {
                    "pane.split" => match direction {
                        Some("left") => "pane::SplitLeft",
                        Some("right") => "pane::SplitRight",
                        Some("up") => "pane::SplitUp",
                        Some("down") => "pane::SplitDown",
                        _ => {
                            return Err(labonair_control::ErrorObject {
                                code: "invalid_params".into(),
                                message: "direction must be left, right, up, or down".into(),
                                data: None,
                            })
                        }
                    },
                    "pane.resize" => match direction {
                        Some("left") => "pane::ResizeLeft",
                        Some("right") => "pane::ResizeRight",
                        Some("up") => "pane::ResizeUp",
                        Some("down") => "pane::ResizeDown",
                        _ => {
                            return Err(labonair_control::ErrorObject {
                                code: "invalid_params".into(),
                                message: "direction must be left, right, up, or down".into(),
                                data: None,
                            })
                        }
                    },
                    "pane.set_label" => "pane::SetLabel",
                    "pane.send_text" => "pane::SendText",
                    _ => "pane::SendKey",
                };
                let mut args = serde_json::Map::new();
                match method {
                    "pane.split" => {
                        if let Some(value) = params.get("ratio") {
                            let Some(ratio) = value.as_f64().filter(|v| *v > 0.0 && *v <= 0.9)
                            else {
                                return Err(labonair_control::ErrorObject {
                                    code: "invalid_params".into(),
                                    message: "ratio must be greater than 0 and at most 0.9".into(),
                                    data: None,
                                });
                            };
                            args.insert("ratio".into(), serde_json::json!(ratio));
                        }
                    }
                    "pane.resize" => {
                        if let Some(value) = params.get("amount") {
                            let Some(amount) = value.as_f64().filter(|v| *v > 0.0 && *v <= 1.0)
                            else {
                                return Err(labonair_control::ErrorObject {
                                    code: "invalid_params".into(),
                                    message: "amount must be greater than 0 and at most 1".into(),
                                    data: None,
                                });
                            };
                            args.insert("amount".into(), serde_json::json!(amount));
                        }
                    }
                    _ => {
                        let key = if method == "pane.set_label" {
                            "label"
                        } else if method == "pane.send_text" {
                            "text"
                        } else {
                            "key"
                        };
                        let max = if key == "text" {
                            65_536
                        } else if key == "key" {
                            32
                        } else {
                            128
                        };
                        let Some(value) = params
                            .get(key)
                            .and_then(serde_json::Value::as_str)
                            .filter(|v| v.len() <= max && (key != "key" || !v.is_empty()))
                        else {
                            return Err(labonair_control::ErrorObject {
                                code: "invalid_params".into(),
                                message: format!("{method} requires a valid `{key}` string"),
                                data: None,
                            });
                        };
                        args.insert(key.into(), serde_json::json!(value));
                    }
                }
                send_control_action(
                    &sender,
                    ControlAction::Run {
                        command: command.into(),
                        args: serde_json::Value::Object(args),
                        target,
                    },
                )
                .await
            }
        }) {
            tracing::error!(%error, method, "could not register direct pane method");
        }
    }
    let notify_descriptor = labonair_control::MethodDescriptor {
        name: "notify".into(),
        description: "Show a notification through the Notifications owner".into(),
        params_schema: serde_json::json!({
            "type": "object",
            "required": ["title", "body"],
            "properties": {
                "title": {"type": "string", "minLength": 1, "maxLength": 256},
                "body": {"type": "string", "maxLength": 4096},
                "level": {"enum": ["info", "warning", "error"]}
            },
            "additionalProperties": false
        }),
        result_schema: serde_json::json!({"type": "object", "properties": {"shown": {"type": "boolean"}}}),
        example: serde_json::json!({"title": "Build complete", "body": "Tests passed", "level": "info"}),
    };
    let sender = commands.clone();
    if let Err(error) = service.register(notify_descriptor, move |params| {
        let sender = sender.clone();
        async move {
            reject_unknown_params(&params, &["title", "body", "level"])?;
            for (key, max) in [("title", 256), ("body", 4096)] {
                let Some(value) = params.get(key).and_then(serde_json::Value::as_str) else {
                    return Err(labonair_control::ErrorObject {
                        code: "invalid_params".into(),
                        message: format!("notify requires string `{key}`"),
                        data: None,
                    });
                };
                if value.len() > max || (key == "title" && value.trim().is_empty()) {
                    return Err(labonair_control::ErrorObject {
                        code: "invalid_params".into(),
                        message: format!("notify `{key}` exceeds its limit or is empty"),
                        data: None,
                    });
                }
            }
            if params.get("level").is_some_and(|level| {
                !["info", "warning", "error"].contains(&level.as_str().unwrap_or(""))
            }) {
                return Err(labonair_control::ErrorObject {
                    code: "invalid_params".into(),
                    message: "notify level must be info, warning, or error".into(),
                    data: None,
                });
            }
            send_control_action(
                &sender,
                ControlAction::Run {
                    command: "notification::Push".into(),
                    args: params,
                    target: Default::default(),
                },
            )
            .await
        }
    }) {
        tracing::error!(%error, "could not register notification method");
    }
    for (name, description) in [
        ("space.list", "List known Spaces"),
        ("tab.list", "List open tabs"),
        ("pane.list", "List open panes"),
    ] {
        let descriptor = labonair_control::MethodDescriptor {
            name: name.into(),
            description: description.into(),
            params_schema: serde_json::json!({"type": "object", "additionalProperties": false}),
            result_schema: serde_json::json!({"type": "array", "items": {"type": "object"}}),
            example: serde_json::json!({}),
        };
        let sender = commands.clone();
        if let Err(error) = service.register(descriptor, move |_| {
            let sender = sender.clone();
            async move { send_control_action(&sender, ControlAction::List(name)).await }
        }) {
            tracing::error!(%error, method = name, "could not register workspace list method");
        }
    }
    let capture_descriptor = labonair_control::MethodDescriptor {
        name: "pane.capture".into(),
        description: "Capture recent terminal output from one pane".into(),
        params_schema: serde_json::json!({
            "type": "object",
            "properties": {
                "target": {"type": "object"},
                "lines": {"type": "integer", "minimum": 1, "maximum": 10000},
                "trim": {"type": "boolean"}
            },
            "additionalProperties": false
        }),
        result_schema: serde_json::json!({"type": "object", "properties": {"pane": {"type": "string"}, "lines": {"type": "array"}, "text": {"type": "string"}}}),
        example: serde_json::json!({"target": {"pane": "watch"}, "lines": 100}),
    };
    let sender = commands.clone();
    if let Err(error) = service.register(capture_descriptor, move |params| {
        let sender = sender.clone();
        async move {
            reject_unknown_params(&params, &["target", "lines", "trim"])?;
            let target = control_target(&params)?;
            let lines = match params.get("lines") {
                None => 200,
                Some(value) => value
                    .as_u64()
                    .ok_or_else(|| labonair_control::ErrorObject {
                        code: "invalid_params".into(),
                        message: "`lines` must be an integer from 1 to 10000".into(),
                        data: None,
                    })? as usize,
            };
            if lines == 0 || lines > 10_000 {
                return Err(labonair_control::ErrorObject {
                    code: "invalid_params".into(),
                    message: "`lines` must be an integer from 1 to 10000".into(),
                    data: None,
                });
            }
            let trim = match params.get("trim") {
                None => false,
                Some(value) => value
                    .as_bool()
                    .ok_or_else(|| labonair_control::ErrorObject {
                        code: "invalid_params".into(),
                        message: "`trim` must be a boolean".into(),
                        data: None,
                    })?,
            };
            send_control_action(
                &sender,
                ControlAction::Run {
                    command: "pane::Capture".into(),
                    args: serde_json::json!({"lines": lines, "trim": trim}),
                    target,
                },
            )
            .await
        }
    }) {
        tracing::error!(%error, "could not register pane capture method");
    }
    for (method, command, description, supports_zoom) in [
        ("pane.focus", "pane::Focus", "Focus one pane", false),
        ("pane.close", "pane::Close", "Close one pane", false),
        ("pane.zoom", "pane::Zoom", "Set or toggle pane zoom", true),
    ] {
        let descriptor = labonair_control::MethodDescriptor {
            name: method.into(),
            description: description.into(),
            params_schema: serde_json::json!({
                "type": "object",
                "required": ["target"],
                "properties": {
                    "target": {"type": "object"},
                    "on": {"type": "boolean"}
                },
                "additionalProperties": false
            }),
            result_schema: serde_json::json!({"type": "object"}),
            example: if supports_zoom {
                serde_json::json!({"target": {"pane": "watch"}, "on": true})
            } else {
                serde_json::json!({"target": {"pane": "watch"}})
            },
        };
        let sender = commands.clone();
        if let Err(error) = service.register(descriptor, move |params| {
            let sender = sender.clone();
            async move {
                if supports_zoom {
                    reject_unknown_params(&params, &["target", "on"])?;
                } else {
                    reject_unknown_params(&params, &["target"])?;
                }
                let target = control_target(&params)?;
                if target.pane.is_none() || target.tab.is_some() {
                    return Err(labonair_control::ErrorObject {
                        code: "invalid_params".into(),
                        message: format!(
                            "{method} requires target.pane and does not accept target.tab"
                        ),
                        data: None,
                    });
                }
                let mut args = serde_json::Map::new();
                if supports_zoom {
                    if let Some(value) = params.get("on") {
                        if !value.is_boolean() {
                            return Err(labonair_control::ErrorObject {
                                code: "invalid_params".into(),
                                message: "`on` must be a boolean".into(),
                                data: None,
                            });
                        }
                        args.insert("on".into(), value.clone());
                    }
                } else if params.get("on").is_some() {
                    return Err(labonair_control::ErrorObject {
                        code: "invalid_params".into(),
                        message: format!("{method} does not accept `on`"),
                        data: None,
                    });
                }
                send_control_action(
                    &sender,
                    ControlAction::Run {
                        command: command.into(),
                        args: serde_json::Value::Object(std::mem::take(&mut args)),
                        target,
                    },
                )
                .await
            }
        }) {
            tracing::error!(%error, method, "could not register pane control method");
        }
    }
    for (method, command, description) in [
        ("tab.focus", "tab::Focus", "Focus one tab"),
        ("tab.close", "tab::Close", "Close one tab"),
    ] {
        let descriptor = labonair_control::MethodDescriptor {
            name: method.into(),
            description: description.into(),
            params_schema: serde_json::json!({"type": "object", "required": ["target"], "properties": {"target": {"type": "object"}}, "additionalProperties": false}),
            result_schema: serde_json::json!({"type": "object"}),
            example: serde_json::json!({"target": {"tab": "editor"}}),
        };
        let sender = commands.clone();
        if let Err(error) = service.register(descriptor, move |params| {
            let sender = sender.clone();
            async move {
                reject_unknown_params(&params, &["target"])?;
                let target = control_target(&params)?;
                if target.tab.is_none() || target.pane.is_some() {
                    return Err(labonair_control::ErrorObject {
                        code: "invalid_params".into(),
                        message: "tab methods require target.tab and do not accept target.pane"
                            .into(),
                        data: None,
                    });
                }
                send_control_action(
                    &sender,
                    ControlAction::Run {
                        command: command.into(),
                        args: serde_json::json!({}),
                        target,
                    },
                )
                .await
            }
        }) {
            tracing::error!(%error, method, "could not register tab control method");
        }
    }
    for (method, command, description) in [
        ("tab.new", "tab::NewTerminal", "Create a terminal tab"),
        ("tab.rename", "tab::Rename", "Rename a tab"),
    ] {
        let descriptor = labonair_control::MethodDescriptor {
            name: method.into(),
            description: description.into(),
            params_schema: serde_json::json!({
                "type": "object",
                "properties": {
                    "target": {"type": "object"},
                    "cwd": {"type": "string"},
                    "label": {"type": "string"},
                    "argv": {"type": "array", "items": {"type": "string"}}
                },
                "additionalProperties": false
            }),
            result_schema: serde_json::json!({"type": ["object", "null"]}),
            example: if method == "tab.new" {
                serde_json::json!({"cwd": "/tmp", "argv": ["cargo", "check"]})
            } else {
                serde_json::json!({"target": {"tab": "editor"}, "label": "work"})
            },
        };
        let sender = commands.clone();
        if let Err(error) = service.register(descriptor, move |params| {
            let sender = sender.clone();
            async move {
                reject_unknown_params(&params, &["target", "cwd", "label", "argv"])?;
                let target = control_target(&params)?;
                let args = if method == "tab.new" {
                    let mut args = serde_json::Map::new();
                    for key in ["cwd", "label", "argv"] {
                        if let Some(value) = params.get(key) {
                            args.insert(key.into(), value.clone());
                        }
                    }
                    serde_json::Value::Object(args)
                } else {
                    if target.tab.is_none() || target.pane.is_some() {
                        return Err(labonair_control::ErrorObject {
                            code: "invalid_params".into(),
                            message:
                                "tab.rename requires target.tab and does not accept target.pane"
                                    .into(),
                            data: None,
                        });
                    }
                    let Some(label) = params.get("label").and_then(serde_json::Value::as_str)
                    else {
                        return Err(labonair_control::ErrorObject {
                            code: "invalid_params".into(),
                            message: "tab.rename requires a string `label`".into(),
                            data: None,
                        });
                    };
                    serde_json::json!({"label": label})
                };
                send_control_action(
                    &sender,
                    ControlAction::Run {
                        command: command.into(),
                        args,
                        target,
                    },
                )
                .await
            }
        }) {
            tracing::error!(%error, method, "could not register tab control method");
        }
    }
    let descriptor = labonair_control::MethodDescriptor {
        name: "command.run".into(),
        description: "Run one registered Labonair command through its owner handler".into(),
        params_schema: serde_json::json!({
            "type": "object",
            "required": ["command"],
            "properties": {
                "command": {"type": "string"},
                "args": {"type": "object"},
                "target": {
                    "type": "object",
                    "properties": {
                        "space": {"type": "string"},
                        "tab": {"type": "string"},
                        "pane": {"type": "string"}
                    },
                    "additionalProperties": false
                }
            }
        }),
        result_schema: serde_json::json!({"type": ["object", "array", "string", "number", "boolean", "null"]}),
        example: serde_json::json!({"command": "tab::NewTerminal", "args": {}}),
    };
    let sender = commands.clone();
    if let Err(error) = service.register(descriptor, move |params| {
        let sender = sender.clone();
        async move {
            let command = params
                .get("command")
                .and_then(serde_json::Value::as_str)
                .filter(|command| !command.is_empty())
                .ok_or_else(|| labonair_control::ErrorObject {
                    code: "invalid_params".into(),
                    message: "command.run requires a non-empty `command` string".into(),
                    data: None,
                })?;
            let args = params
                .get("args")
                .cloned()
                .unwrap_or_else(|| serde_json::json!({}));
            if !args.is_object() {
                return Err(labonair_control::ErrorObject {
                    code: "invalid_params".into(),
                    message: "command.run `args` must be an object".into(),
                    data: None,
                });
            }
            let target = control_target(&params)?;
            send_control_action(
                &sender,
                ControlAction::Run {
                    command: command.to_owned(),
                    args,
                    target,
                },
            )
            .await
        }
    }) {
        tracing::error!(%error, "could not register control command handler");
    }
    service
}

fn sync_control_server(
    composition: &AppComposition,
    tokio: &TokioHandle,
    commands: tokio::sync::mpsc::Sender<ControlCommandRequest>,
    command_descriptors: Vec<serde_json::Value>,
    keybindings: Vec<serde_json::Value>,
    cx: &App,
) {
    let enabled = GeneralSettings::try_get(cx).is_some_and(|settings| {
        settings.control_socket() == labonair_settings::content::general::ControlSocketSetting::On
    });
    let manager = composition.control_server().clone();
    let events = composition.automation_events().clone();
    let service = control_service(events, commands, command_descriptors, keybindings);
    let data_dir = labonair_filesystem::paths::data_dir();
    tokio.spawn(async move {
        if let Err(error) = manager.set_enabled(enabled, data_dir, service).await {
            tracing::warn!(%error, "could not update the automation control socket");
        }
    });
}

/// Ask the platform for one project directory and apply the result through
/// the workspace's explicit identity boundary. The shell owns the platform
/// picker, but it does not own project state.
fn open_project_picker(workspace: Entity<Workspace>, cx: &mut Context<AppShell>) {
    let receiver = cx.prompt_for_paths(PathPromptOptions {
        files: false,
        directories: true,
        multiple: false,
        prompt: Some("Open Project".into()),
    });

    cx.spawn(async move |_this, cx| {
        let result = receiver.await;
        match result {
            Ok(Ok(Some(paths))) => {
                let Some(root) = paths.into_iter().find(|path| path.is_dir()) else {
                    let _ = cx.update(|app| {
                        notification_center(app).update(app, |center, cx| {
                            center.push(
                                Notification::error(
                                    "Open Project",
                                    "The selected path is not an accessible folder.",
                                ),
                                cx,
                            );
                        });
                    });
                    return;
                };
                let _ = workspace.update(cx, |workspace, cx| {
                    workspace.open_project_in_place(root, cx);
                });
            }
            Ok(Err(error)) => {
                let message = format!("The project folder picker could not be opened: {error}");
                let _ = cx.update(|app| {
                    notification_center(app).update(app, |center, cx| {
                        center.push(Notification::error("Open Project", message), cx);
                    });
                });
            }
            Ok(Ok(None)) | Err(_) => {}
        }
    })
    .detach();
}

/// Same platform picker as [`open_project_picker`], but the resolved folder
/// creates and switches to a *new* Space (T20-008) instead of re-rooting the
/// current one — the Workspace/shell boundary is identical, just a different
/// `Workspace` entry point on success.
fn new_project_space_picker(workspace: Entity<Workspace>, cx: &mut Context<AppShell>) {
    let receiver = cx.prompt_for_paths(PathPromptOptions {
        files: false,
        directories: true,
        multiple: false,
        prompt: Some("New Space from Folder".into()),
    });

    cx.spawn(async move |_this, cx| {
        let result = receiver.await;
        match result {
            Ok(Ok(Some(paths))) => {
                let Some(root) = paths.into_iter().find(|path| path.is_dir()) else {
                    let _ = cx.update(|app| {
                        notification_center(app).update(app, |center, cx| {
                            center.push(
                                Notification::error(
                                    "New Space",
                                    "The selected path is not an accessible folder.",
                                ),
                                cx,
                            );
                        });
                    });
                    return;
                };
                let _ = workspace.update(cx, |workspace, cx| {
                    workspace.create_space_from_project(root, cx);
                });
            }
            Ok(Err(error)) => {
                let message = format!("The project folder picker could not be opened: {error}");
                let _ = cx.update(|app| {
                    notification_center(app).update(app, |center, cx| {
                        center.push(Notification::error("New Space", message), cx);
                    });
                });
            }
            Ok(Ok(None)) | Err(_) => {}
        }
    })
    .detach();
}

/// Rebuild the AI live-bridge [`LiveSnapshot`] from the current workspace +
/// explorer state. Called event-driven (T17-006) from `cx.observe` on the
/// workspace + explorer, instead of every frame.
/// Open the forwards popover, or the editor when there are no forwards (the
/// statusbar item is hidden then).
fn manage_forwards(
    forwards_view: &Entity<labonair_forwards_ui::ForwardsView>,
    workspace: &Entity<Workspace>,
    cx: &mut Context<AppShell>,
) {
    if forwards_view.read(cx).rows().is_empty() {
        workspace.update(cx, |w, cx| {
            w.handle_forwards_event(
                labonair_forwards::ForwardsUiEvent::New {
                    host_id: None,
                    quick: None,
                },
                cx,
            )
        });
    } else {
        forwards_view.update(cx, |v, cx| v.request_open(cx));
    }
}

pub(crate) fn refresh_live_snapshot(
    workspace: &Entity<Workspace>,
    explorer: &Entity<ExplorerView>,
    bridge: &WorkspaceLiveBridge,
    cx: &App,
) {
    let _span = tracing::trace_span!(target: "labonair::perf", "live_snapshot_recompute").entered();
    let ws = workspace.read(cx);
    bridge.set_snapshot(LiveSnapshot {
        cwd: ws.active_cwd(cx),
        workspace_root: explorer.read(cx).root().map(|p| p.display().to_string()),
        terminal_lines: ws.active_terminal_lines(200, cx),
        ssh_tab_id: ws.active_remote_target(cx).map(|(_, sid)| sid),
        has_terminal: ws.active_is_terminal(cx),
    });
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn bootstrap(
    theme: Entity<ThemeStore>,
    background: Entity<BackgroundStore>,
    notifications: Entity<NotificationCenter>,
    composition: AppComposition,
    tokio: TokioHandle,
    window: &mut Window,
    cx: &mut Context<AppShell>,
) -> AppShell {
    // T18-006: one-time migration of the legacy `barItemPlacements` blob into
    // `statusBarItemPlacements`. Must run before the first `StatusItemRegistry`
    // build (`register_builtin_status_items` below reloads placements right
    // after registering every item).
    match labonair_workspace::status_placements::migrate_legacy_status_bar_placements(
        &labonair_filesystem::paths::config_dir(),
    ) {
        Ok(outcome) => tracing::info!("bar item placement migration: {outcome:?}"),
        Err(err) => tracing::warn!("bar item placement migration failed: {err}"),
    }

    // User theme files: load, watch, and report skipped files (R10-002).
    crate::theme_loader::load_and_watch(&theme, cx);
    crate::path_install::init(cx);
    crate::agent_skill::init(cx);

    cx.observe(&background, |_, _, cx| cx.notify()).detach();

    let registry = Arc::new(TerminalRegistry::new());
    let local_terminal_access = Arc::new(TerminalRegistryAccess::new(registry.clone()));
    let mcp_access = Arc::new(McpSessionAccessAdapter::new(
        composition.mcp().clone(),
        composition.db().clone(),
    ));
    let agent_access_service: Arc<dyn McpSessionAccessService> = mcp_access.clone();
    let mcp_tab_operations: Arc<dyn McpTabOperationService> = mcp_access;
    let mcp_server_access = labonair_mcp_server::McpServerAccess::new(
        composition.ssh().clone(),
        local_terminal_access,
        composition.db().clone(),
        composition.secrets().clone(),
        composition.events().clone(),
    );
    let agent_access =
        cx.new(|_| AgentAccessStore::new(agent_access_service.clone(), tokio.clone()));

    // The Rust `McpState` boots with no persistence of its own — mirror the
    // saved preferences into it once at startup. Port/timeout/auto-revoke first
    // so the listener, if enabled, comes up on the right port.
    {
        let prefs = McpPreferences::load_from(&labonair_filesystem::paths::config_dir());
        agent_access.update(cx, |s, cx| {
            s.hydrate(prefs.bridge_enabled, prefs.notify_on_activity, cx)
        });
        let mcp_server_access = mcp_server_access.clone();
        let mcp_state = composition.mcp().clone();
        tokio.spawn(async move {
            let _ = mcp_set_port(prefs.bridge_port, mcp_server_access.clone(), &mcp_state).await;
            let _ =
                mcp_set_max_command_timeout_secs(prefs.max_command_timeout_secs, &mcp_state).await;
            let _ = mcp_set_auto_revoke_minutes(prefs.auto_revoke_minutes, &mcp_state).await;
            if prefs.bridge_enabled {
                let _ = mcp_set_enabled(true, mcp_server_access, &mcp_state).await;
            }
        });
    }

    // Workspace startup state is loaded and claimed by the Workspace owner on
    // a background executor. The empty compatibility snapshot prevents the
    // constructor from opening a local default tab before that atomic claim.
    let session_snapshot = Some(labonair_workspace::session_v3::SpacesSnapshotV3::new(
        Vec::new(),
        0,
    ));
    // SSH / SFTP / transfers: the in-process services plus, when the user opts
    // in (`terminal.sessionHost = detached`), the background session host's
    // proxies. The router picks per connection and keeps each session on the
    // host it was created on (ADR 0009); in `app` mode it only forwards.
    let routed = crate::session_host::routed_services(&composition, cx);
    let ssh_service: Arc<dyn SshConnectionService> = Arc::new(routed.clone());
    let ssh_pty_service: Arc<dyn SshPtyService> = Arc::new(routed.clone());
    let ssh_remote_service: Arc<dyn SshRemoteCommandService> = Arc::new(routed.clone());
    let ssh_remote_file_service: Arc<dyn SshRemoteFileService> = Arc::new(routed.clone());
    let ssh_forward_service: Arc<dyn SshForwardService> = Arc::new(routed.clone());
    let ssh_tester: Arc<dyn SshConnectionTester> = Arc::new(
        labonair_ssh_transport::contract::SshConnectionTesterAdapter::new(
            composition.trust().clone(),
            composition.db().clone(),
            composition.secrets().clone(),
            composition.events().clone(),
        ),
    );
    let ssh_config: Arc<dyn SshConfigService> = Arc::new(
        labonair_ssh_transport::contract::SshConfigServiceAdapter::new(composition.db().clone()),
    );
    let ssh_event_source: Arc<dyn SshEventSource> = Arc::new(
        labonair_ssh_transport::contract::SshEventSourceAdapter::new(composition.events().clone()),
    );
    let mcp_event_source: Arc<dyn McpEventSource> =
        Arc::new(McpEventSourceAdapter::new(composition.events().clone()));
    let host_manager = {
        let mcp_state_for_host_events = composition.mcp().clone();
        let events_for_host_events = composition.events().clone();
        let host_event_handler = Arc::new(move |event| {
            labonair_mcp_server::revoke_agent_access(
                &mcp_state_for_host_events,
                &events_for_host_events,
                event,
            )
        });
        cx.new(|cx| {
            HostManagerView::new(
                composition.db().clone(),
                composition.secrets().clone(),
                labonair_filesystem::paths::data_dir(),
                Some(host_event_handler),
                ssh_tester,
                ssh_config.clone(),
                tokio.clone(),
                theme.clone(),
                cx,
            )
        })
    };
    let sftp_session_service: Arc<dyn SftpSessionService> = Arc::new(routed.clone());
    let sftp_browser_service: Arc<dyn SftpBrowserService> = Arc::new(routed.clone());
    let transfer_service: Arc<dyn TransferService> = Arc::new(routed);
    let transfer_events: Arc<dyn TransferEventSource> = Arc::new(
        labonair_transfers_ssh::adapter::TransferEventSourceAdapter::new(
            composition.events().clone(),
        ),
    );
    let git_service: Arc<dyn labonair_git::GitService> =
        Arc::new(labonair_git_transport::GitTransportService::new(
            composition.ssh().clone(),
            composition.events().clone(),
        ));
    let git_graph_service: Arc<dyn labonair_git::GitGraphService> =
        Arc::new(labonair_git_transport::GitGraphTransportService::new(
            composition.ssh().clone(),
            composition.events().clone(),
        ));
    let transfers = cx.new(|cx| {
        TransfersView::new(
            transfer_service.clone(),
            transfer_events,
            tokio.clone(),
            theme.clone(),
            cx,
        )
    });
    // Workspace/Terminal render a background layer but must not depend on
    // `labonair-background` for image storage/import/decoding (B02): inject
    // the narrow presentation capability instead of the concrete store.
    let background_host = labonair_background::host(&background, cx);
    let workspace = cx.new(|cx| {
        Workspace::new(
            registry,
            composition.automation_events().clone(),
            theme.clone(),
            background_host,
            ssh_service.clone(),
            ssh_pty_service.clone(),
            ssh_remote_service.clone(),
            ssh_remote_file_service.clone(),
            ssh_forward_service.clone(),
            sftp_session_service.clone(),
            sftp_browser_service.clone(),
            git_service.clone(),
            git_graph_service.clone(),
            ssh_event_source,
            mcp_event_source,
            agent_access_service,
            mcp_tab_operations,
            transfer_service,
            tokio.clone(),
            agent_access.clone(),
            {
                // Workspace's continuous host-data needs (picker rows, tunnel
                // status) still go through this narrow `HostView` contract;
                // separately, `host_manager.clone()` below hands Workspace the
                // concrete entity too, for rendering the `Hosts` tab body
                // (supersedes R08-012, which avoided that — see host-manager
                // window→tab migration).
                let hm = host_manager.clone();
                labonair_hosts_host::HostView::new(
                    {
                        let hm = hm.clone();
                        move |cx| hm.read(cx).host_ids()
                    },
                    {
                        let hm = hm.clone();
                        move |id, cx| hm.read(cx).host_name(id)
                    },
                    {
                        let hm = hm.clone();
                        move |id, cx| hm.read(cx).route_labels(id)
                    },
                    {
                        let hm = hm.clone();
                        move |cx| hm.read(cx).picker_rows()
                    },
                    {
                        let hm = hm.clone();
                        move |n, cx| hm.read(cx).recent_picker_rows(n)
                    },
                    {
                        let hm = hm.clone();
                        move |id, status, cx| {
                            hm.update(cx, |h, cx| h.set_status(id, status, cx));
                        }
                    },
                    {
                        let hm = hm.clone();
                        move |states, cx| {
                            hm.update(cx, |h, cx| h.set_forward_states(states, cx));
                        }
                    },
                    {
                        let hm = hm.clone();
                        move |host_id, cx| hm.read(cx).saved_forwards(host_id)
                    },
                    move |host_id, forward, cx| {
                        hm.update(cx, |h, cx| h.save_forward(host_id, forward, cx));
                    },
                )
            },
            host_manager.clone(),
            session_snapshot,
            window,
            cx,
        )
    });
    workspace.update(cx, |workspace, cx| workspace.start_shared_storage(cx));
    let forwards_view = cx.new(|_| labonair_forwards_ui::ForwardsView::new());
    // Workspace emits intent for cross-surface navigation it can't present
    // itself (the project-folder picker is a native OS dialog).
    cx.subscribe_in(&workspace, window, {
        let forwards_view = forwards_view.clone();
        move |this, _, event: &WorkspaceEvent, _window, cx| match event {
            WorkspaceEvent::OpenProject => open_project_picker(this.workspace.clone(), cx),
            WorkspaceEvent::NewProjectSpace => new_project_space_picker(this.workspace.clone(), cx),
            WorkspaceEvent::OpenHosts => {
                labonair_settings_ui::open_settings_window(Some("hosts"), cx)
            }
            WorkspaceEvent::OpenLanguagePicker => {
                this.show_command_palette(Some(CommandSubmenu::EditorLanguage), _window, cx)
            }
            WorkspaceEvent::OpenForwardEditor {
                host_id,
                quick,
                edit,
            } => {
                this.open_forward_editor(host_id.clone(), quick.clone(), edit.clone(), _window, cx)
            }
            WorkspaceEvent::ManageForwards => manage_forwards(&forwards_view, &this.workspace, cx),
            WorkspaceEvent::OpenForwardPrompt(id) => {
                this.open_forward_prompt(id.clone(), _window, cx)
            }
            WorkspaceEvent::QuitConfirmed { stop_all } => {
                if *stop_all {
                    finalize_quit(&this.workspace, _window, cx, false);
                    this.workspace
                        .update(cx, |w, cx| w.quit_and_stop_all_sessions(cx));
                } else {
                    finalize_quit(&this.workspace, _window, cx, true);
                    _window.remove_window();
                }
            }
            WorkspaceEvent::ManageTerminals => {
                this.show_command_palette(Some(CommandSubmenu::Terminals), _window, cx)
            }
            WorkspaceEvent::DiffCursorFile(_) => {}
        }
    })
    .detach();
    // Shell re-render on workspace change — keeps the `.when(can_split)` action
    // bindings in `render` in sync with the active tab.
    cx.observe(&workspace, |_, _, cx| cx.notify()).detach();

    // Route the Transfers UI completion signal to the SFTP pane refresh. The
    // transfer view emits only the typed event (`docs/registries.md`); the
    // composition root owns the Workspace-side wiring so `transfers-ui` does
    // not depend on `labonair-workspace`.
    cx.subscribe(&transfers, {
        let workspace = workspace.clone();
        move |_this, _transfers, event: &TransferUiEvent, cx| {
            let TransferUiEvent::Completed {
                session_id,
                direction,
            } = event;
            workspace.update(cx, |workspace, cx| {
                workspace.refresh_sftp_after_transfer(session_id, *direction, cx);
            });
        }
    })
    .detach();

    // Forwards statusbar item: the workspace snapshot feeds the view; the
    // view's typed requests are performed by the workspace (ADR 0016).
    cx.subscribe(&forwards_view, {
        let workspace = workspace.clone();
        move |_this, _view, event: &labonair_forwards::ForwardsUiEvent, cx| {
            // The popover footer ("Manage in Hosts") opens the Hosts page.
            if matches!(event, labonair_forwards::ForwardsUiEvent::Manage { .. }) {
                labonair_settings_ui::open_settings_window(Some("hosts"), cx);
                return;
            }
            workspace.update(cx, |w, cx| w.handle_forwards_event(event.clone(), cx));
        }
    })
    .detach();
    cx.observe_in(&workspace, window, |this, _, window, cx| {
        this.sync_forward_prompt_modal(window, cx)
    })
    .detach();
    cx.observe(&workspace, {
        let forwards_view = forwards_view.clone();
        move |_this, workspace, cx| {
            let rows = {
                let w = workspace.read(cx);
                labonair_forwards_ui::build_rows(w.forwards(), |id| w.forward_host_label(id, cx))
            };
            forwards_view.update(cx, |view, cx| view.set_rows(rows, cx));
        }
    })
    .detach();

    let git_panel =
        cx.new(|cx| GitPanelView::new(git_service.clone(), tokio.clone(), theme.clone(), cx));
    // DiffView cursor → Source Control selection (spec §9).
    cx.subscribe_in(&workspace, window, {
        let git_panel = git_panel.clone();
        move |_, _, event: &WorkspaceEvent, _window, cx| {
            if let WorkspaceEvent::DiffCursorFile(path) = event {
                git_panel.update(cx, |panel, cx| panel.reveal_path(path, cx));
            }
        }
    })
    .detach();
    // Source Control emits neutral requests; the workspace owns each surface's
    // lifecycle and idempotent open/focus behavior.
    cx.subscribe_in(
        &git_panel,
        window,
        |this, _, event: &ScmEvent, _window, cx| match event {
            ScmEvent::OpenProjectDiff(req) => {
                let req = req.clone();
                this.workspace
                    .update(cx, |w, cx| w.open_project_diff(req, cx));
            }
            ScmEvent::OpenGitGraph => {
                this.workspace.update(cx, |w, cx| w.open_git_graph_tab(cx));
            }
        },
    )
    .detach();

    let git_graph =
        cx.new(|cx| GitGraphView::new(git_graph_service, tokio.clone(), theme.clone(), cx));
    // The workspace renders the Git Graph as a `TabKind::GitGraph` tab — share
    // this single entity so the app-shell keeps feeding it the active CWD.
    workspace.update(cx, |w, _cx| w.set_git_graph(git_graph.clone()));

    // Git Graph → workspace Diff tab. The panel no longer renders commit diffs
    // inline; "View Changes" emits a neutral request the workspace opens as the
    // single read-only Diff item (mirrors the Source-Control panel's flow).
    cx.subscribe_in(
        &git_graph,
        window,
        |this, _, event: &labonair_panel_git_graph::GitGraphEvent, _window, cx| match event {
            labonair_panel_git_graph::GitGraphEvent::OpenCommitDiff {
                repo_root,
                session_id,
                hash,
                subject,
            } => {
                let req = labonair_panel::ProjectDiffRequest {
                    repo_root: repo_root.clone(),
                    session_id: session_id.clone(),
                    source: labonair_panel::DiffSource::Commit {
                        hash: hash.clone(),
                        subject: subject.clone(),
                    },
                    files: Vec::new(),
                    selected: None,
                    mode: labonair_panel::ProjectDiffMode::Unified,
                };
                this.workspace
                    .update(cx, |w, cx| w.open_project_diff(req, cx));
            }
        },
    )
    .detach();

    // The one settings -> theme bridge (ADR 0017): applies the persisted
    // state now and re-derives colour mode, typography, metrics and themes on
    // every `SettingsStore` change, whoever wrote it.
    labonair_theme_ui::install_settings_bridge(&theme, cx);
    cx.observe(&host_manager, |_, _, cx| cx.notify()).detach();
    let main_window = window.window_handle();
    let forwards_for_manage = forwards_view.clone();
    cx.subscribe(
        &host_manager,
        move |this, _, event: &HostManagerEvent, cx| {
            let request = match event {
                HostManagerEvent::Open(request) => request,
                HostManagerEvent::ForwardAction {
                    forward_id, action, ..
                } => {
                    let id = labonair_ssh::ForwardId(forward_id.clone());
                    let event = match action {
                        ForwardAction::Start => labonair_forwards::ForwardsUiEvent::Toggle(id),
                        ForwardAction::Stop => labonair_forwards::ForwardsUiEvent::Close(id),
                    };
                    this.workspace
                        .update(cx, |w, cx| w.handle_forwards_event(event, cx));
                    return;
                }
                HostManagerEvent::EditForward { host_id, edit } => {
                    this.workspace.update(cx, |w, cx| {
                        w.request_forward_editor(host_id.clone(), edit.clone(), cx)
                    });
                    return;
                }
                HostManagerEvent::ForwardsSaved { host_id, forwards } => {
                    this.workspace
                        .update(cx, |w, cx| w.apply_saved_forwards(host_id, forwards, cx));
                    return;
                }
                HostManagerEvent::ManageForwards { .. } => {
                    manage_forwards(&forwards_for_manage, &this.workspace, cx);
                    return;
                }
            };
            this.workspace.update(cx, |workspace, cx| {
                workspace.enqueue_host_request(request.clone(), cx)
            });
            // The Hosts page lives in the Settings window; the new connection
            // opens as a tab in the main window, so bring it forward.
            let _ = main_window.update(cx, |_, main_window, _| main_window.activate_window());
        },
    )
    .detach();
    // Auto-updater (T15-005). Create its owner entity before composing the
    // command registry so its command handler can be registered at startup.
    let updater = cx.new(|cx| UpdaterView::new(tokio.clone(), theme.clone(), cx));
    if GeneralSettings::try_get(cx)
        .map(|s| s.check_for_updates())
        .unwrap_or(true)
    {
        updater.update(cx, |u, cx| u.run_check(false, cx));
    }

    let command_palette = cx.new(|cx| CommandPalette::new(theme.clone(), workspace.clone(), cx));
    cx.subscribe_in(
        &command_palette,
        window,
        |this, _, event: &PaletteEvent, window, cx| {
            this.handle_palette_event(event.clone(), window, cx);
        },
    )
    .detach();

    // `keymap.json` (T19-008): load + merge + bind, publish the display
    // global, then live-watch the file so an edit takes effect with no
    // restart. Must run after the theme/prefs wiring above so a startup
    // banner (if the shipped default asset somehow fails to parse) has a
    // notification center to post into.
    // Build the command metadata and behaviour registry before keymap loading:
    // default shortcut resolution must use the same descriptors that the
    // palette receives later.
    let shell = cx.entity();
    let (control_command_tx, mut control_command_rx) =
        tokio::sync::mpsc::channel::<ControlCommandRequest>(64);
    cx.set_global(ScriptCommandClient {
        commands: control_command_tx.clone(),
    });
    let control_shell = shell.clone();
    let control_window = window.window_handle();
    let control_database = composition.db().clone();
    cx.spawn(async move |_, cx| {
        while let Some(request) = control_command_rx.recv().await {
            let ControlCommandRequest { action, reply } = request;
            let (command, args, target, origin) = match action {
                ControlAction::List(list) => {
                    let result = cx.update_window(control_window, |_, _, cx| {
                        control_shell.update(cx, |shell, cx| shell.control_list(list, cx))
                    });
                    let result = match result {
                        Ok(Ok(value)) => Ok(value),
                        Ok(Err(error)) => Err(labonair_control::ErrorObject {
                            code: error.code.as_str().into(),
                            message: error.message,
                            data: None,
                        }),
                        Err(error) => Err(labonair_control::ErrorObject {
                            code: "unavailable".into(),
                            message: format!("could not read workspace state: {error}"),
                            data: None,
                        }),
                    };
                    let _ = reply.send(result);
                    continue;
                }
                ControlAction::ReloadConfig => {
                    let reload = cx.update_window(control_window, |_, _, cx| {
                        labonair_settings::reload_user_layer(cx)
                    });
                    let reload = match reload {
                        Ok(reload) => reload,
                        Err(error) => {
                            let _ = reply.send(Err(labonair_control::ErrorObject {
                                code: "unavailable".into(),
                                message: format!("could not start settings reload: {error}"),
                                data: None,
                            }));
                            continue;
                        }
                    };
                    if let Err(error) = reload.await {
                        let _ = reply.send(Err(labonair_control::ErrorObject {
                            code: "failed".into(),
                            message: format!("could not reload user settings: {error}"),
                            data: None,
                        }));
                        continue;
                    }
                    let keymap = cx.update_window(control_window, |_, _, cx| {
                        control_shell.update(cx, |shell, cx| {
                            crate::keymap_loader::reload_and_apply(cx, &shell.command_registry);
                        })
                    });
                    match keymap {
                        Ok(()) => {
                            let _ = reply.send(Ok(serde_json::json!({
                                "settings": "reloaded",
                                "keymap": "reloaded"
                            })));
                        }
                        Err(error) => {
                            let _ = reply.send(Err(labonair_control::ErrorObject {
                                code: "unavailable".into(),
                                message: format!("could not reload key bindings: {error}"),
                                data: None,
                            }));
                        }
                    }
                    continue;
                }
                ControlAction::ConfigCheck => {
                    let result = cx.update_window(control_window, |_, _, cx| {
                        control_shell.update(cx, |shell, cx| shell.control_config_check(cx))
                    });
                    let result = result.map_err(|error| labonair_control::ErrorObject {
                        code: "unavailable".into(),
                        message: format!("could not inspect loaded settings: {error}"),
                        data: None,
                    });
                    let _ = reply.send(result);
                    continue;
                }
                ControlAction::Run {
                    command,
                    args,
                    target,
                } => (
                    command,
                    args,
                    target,
                    labonair_command_palette_core::CommandOrigin::Cli,
                ),
                ControlAction::RunLua {
                    command,
                    args,
                    target,
                } => (
                    command,
                    args,
                    target,
                    labonair_command_palette_core::CommandOrigin::Lua,
                ),
            };
            let host = cx.update_window(control_window, |_, _, cx| {
                control_shell.update(cx, |shell, cx| {
                    shell.control_command_host(&command, &target, cx)
                })
            });
            let host = match host {
                Ok(Ok(host)) => host,
                Ok(Err(error)) => {
                    let _ = reply.send(Err(labonair_control::ErrorObject {
                        code: error.code.as_str().into(),
                        message: error.message,
                        data: None,
                    }));
                    continue;
                }
                Err(error) => {
                    let _ = reply.send(Err(labonair_control::ErrorObject {
                        code: "unavailable".into(),
                        message: format!("could not resolve command target: {error}"),
                        data: None,
                    }));
                    continue;
                }
            };
            if let Some(host_id) = host {
                let database = control_database.clone();
                let policy = tokio::task::spawn_blocking(move || {
                    labonair_hosts::store::host_blocks_agent_access(&database, &host_id)
                })
                .await;
                match policy {
                    Ok(Ok(false)) => {}
                    Ok(Ok(true)) => {
                        let _ = reply.send(Err(labonair_control::ErrorObject {
                            code: "denied".into(),
                            message: "automation access is blocked for this SSH host".into(),
                            data: None,
                        }));
                        continue;
                    }
                    Ok(Err(error)) => {
                        let _ = reply.send(Err(labonair_control::ErrorObject {
                            code: "denied".into(),
                            message: error,
                            data: None,
                        }));
                        continue;
                    }
                    Err(error) => {
                        let _ = reply.send(Err(labonair_control::ErrorObject {
                            code: "denied".into(),
                            message: format!("could not verify SSH host access policy: {error}"),
                            data: None,
                        }));
                        continue;
                    }
                }
            }
            let result = cx.update_window(control_window, |_, window, cx| {
                control_shell.update(cx, |shell, cx| {
                    shell.run_control_command(&command, &args, target, origin, window, cx)
                })
            });
            let result = match result {
                Ok(Ok(value)) => Ok(value),
                Ok(Err(error)) => Err(labonair_control::ErrorObject {
                    code: error.code.as_str().into(),
                    message: error.message,
                    data: None,
                }),
                Err(error) => Err(labonair_control::ErrorObject {
                    code: "unavailable".into(),
                    message: format!("could not dispatch command: {error}"),
                    data: None,
                }),
            };
            let _ = reply.send(result);
        }
    })
    .detach();
    let search_shell = shell.clone();
    let search_toggle: labonair_workspace::command_provider::SearchToggleHandler =
        Rc::new(move |window: &mut Window, app: &mut App| {
            search_shell.update(app, |shell, cx| shell.toggle_search_overlay(window, cx));
        });
    let file_finder_shell = shell.clone();
    let file_finder_toggle: labonair_workspace::command_provider::FileFinderToggleHandler =
        Rc::new(move |window: &mut Window, app: &mut App| {
            file_finder_shell.update(app, |shell, cx| shell.toggle_file_finder(window, cx));
        });
    let onboarding_shell = shell.clone();
    let onboarding_open: labonair_onboarding::command_provider::OpenHandler =
        Rc::new(move |window: &mut Window, app: &mut App| {
            onboarding_shell.update(app, |shell, cx| shell.open_onboarding(true, window, cx));
        });
    let palette_shell = shell;
    let host_picker_shell = palette_shell.clone();
    let palette_toggle: labonair_command_palette::command_provider::ToggleHandler =
        Rc::new(move |window: &mut Window, app: &mut App| {
            palette_shell.update(app, |shell, cx| shell.toggle_command_palette(window, cx));
        });
    let clear_palette_history: labonair_command_palette::command_provider::ClearHistoryHandler = {
        let palette = command_palette.clone();
        Rc::new(move |_window: &mut Window, app: &mut App| {
            palette.update(app, |palette, cx| palette.clear_history(cx));
        })
    };
    let palette_handlers = labonair_command_palette::command_provider::PaletteHandlers {
        toggle: palette_toggle,
        clear_history: clear_palette_history,
    };
    let host_picker: labonair_hosts_ui::command_provider::HostPickerHandler =
        Rc::new(move |sftp: bool, window: &mut Window, app: &mut App| {
            host_picker_shell.update(app, |shell, cx| {
                let page = if sftp {
                    CommandSubmenu::SftpHosts
                } else {
                    CommandSubmenu::Hosts
                };
                shell.show_command_palette(Some(page), window, cx);
            });
        });
    let mut command_registry = crate::commands::register_builtin_commands_for(
        &workspace,
        &updater,
        palette_handlers,
        search_toggle,
        file_finder_toggle,
        host_picker,
        onboarding_open,
    );
    crate::keymap_loader::reload_and_apply(cx, &command_registry);
    let keymap_control_registry = command_registry.clone();
    let keymap_control_composition = composition.clone();
    let keymap_control_tokio = tokio.clone();
    let keymap_control_sender = control_command_tx.clone();
    crate::keymap_loader::watch(cx, command_registry.clone(), move |cx| {
        sync_control_server(
            &keymap_control_composition,
            &keymap_control_tokio,
            keymap_control_sender.clone(),
            control_command_descriptors(&keymap_control_registry, cx),
            control_keybindings(&keymap_control_registry, cx),
            cx,
        );
    });
    set_settings_deps(
        settings_services(
            cx.entity(),
            window.window_handle(),
            host_manager.clone(),
            cx,
        ),
        tokio.clone(),
        cx,
    );
    // Snippets no longer holds the workspace entity (R08-003): it runs
    // snippets through this narrow execution-host contract wired to the
    // active Workspace.
    let snippet_exec_host = {
        let ws = workspace.clone();
        labonair_snippets_host::SnippetExecutionHost::new(
            {
                let ws = ws.clone();
                move |command, cx| {
                    ws.update(cx, |w, cx| w.inject_into_active_terminal(command, cx));
                }
            },
            {
                let ws = ws.clone();
                move |cwd, command, window, cx| {
                    ws.update(cx, |w, cx| w.run_snippet_local(cwd, command, window, cx));
                }
            },
            {
                let ws = ws.clone();
                move |host_id, command, window, cx| {
                    ws.update(cx, |w, cx| {
                        w.run_snippet_ssh_terminal(host_id, command, window, cx)
                    });
                }
            },
            move |host_id, cx| ws.read(cx).ssh_session_for_host(host_id),
        )
    };
    let snippets = cx.new(|cx| {
        let ssh_executor =
            std::sync::Arc::new(labonair_snippets_ssh::exec::SshSnippetExecutor::new(
                composition.ssh().clone(),
                composition.snippet_run().clone(),
            ));
        SnippetsView::new(
            composition.db().clone(),
            tokio.clone(),
            theme.clone(),
            snippet_exec_host,
            ssh_executor,
            cx,
        )
    });

    // Dynamic palette actions are contributed by their owning capabilities.
    // The shell supplies only narrow composition callbacks for operations
    // that cross an entity boundary (for example opening a host in the
    // workspace). It does not decode feature-specific action variants.
    labonair_workspace::command_provider::register_palette_action_handlers(
        command_registry.palette_action_handlers_mut(),
        &workspace,
    );
    labonair_workspace::command_provider::register_forwards_palette_handlers(
        command_registry.palette_action_handlers_mut(),
        &workspace,
    );
    let host_workspace = workspace.clone();
    let open_host: labonair_hosts_ui::command_provider::HostOpenHandler =
        Rc::new(move |request, window, cx| {
            host_workspace.update(cx, |workspace, cx| {
                workspace.open_host_request(request, window, cx);
            });
        });
    labonair_hosts_ui::command_provider::register_palette_action_handlers(
        command_registry.palette_action_handlers_mut(),
        open_host,
    );
    labonair_settings::command_provider::register_palette_action_handlers(
        command_registry.palette_action_handlers_mut(),
    );
    labonair_theme_ui::command_provider::register_palette_action_handlers(
        command_registry.palette_action_handlers_mut(),
        &theme,
    );
    labonair_panel_scm::register_palette_action_handlers(
        command_registry.palette_action_handlers_mut(),
        &git_panel,
    );
    labonair_panel_snippets::register_palette_action_handlers(
        command_registry.palette_action_handlers_mut(),
        &snippets,
    );

    // The AI live-bridge stays wired to the workspace (snapshot feed + command
    // drain below) even though the frontend AI panel is parked — the bridge is
    // the reusable seam for the AI-system rebuild.
    let live_bridge = WorkspaceLiveBridge::new();

    // Explorer no longer holds the workspace entity (R07-004): it opens files,
    // terminals and previews through this narrow host contract, and the
    // observer below re-notifies it when the active editor changes.
    let explorer_remote = Arc::new(crate::explorer_service::SftpExplorerService::new(
        sftp_session_service.clone(),
        sftp_browser_service.clone(),
    ));
    let explorer_host = {
        let ws = workspace.clone();
        labonair_explorer_host::ExplorerHost::with_remote_service(
            {
                let ws = ws.clone();
                move |path, peek, window, cx| {
                    ws.update(cx, |w, cx| w.open_file(path, peek, window, cx));
                }
            },
            {
                let ws = ws.clone();
                move |cwd, window, cx| {
                    ws.update(cx, |w, cx| w.new_terminal_tab_in(Some(cwd), window, cx));
                }
            },
            {
                let ws = ws.clone();
                move |target, window, cx| {
                    ws.update(cx, |w, cx| w.open_preview(target, window, cx));
                }
            },
            {
                let ws = ws.clone();
                move |cx| ws.read(cx).active_file_path(cx)
            },
            explorer_remote,
        )
        .with_open_remote_file({
            let ws = ws.clone();
            move |ssh_id, path, _window, cx| {
                ws.update(cx, |w, cx| w.open_remote_file(ssh_id, path, cx));
            }
        })
        .with_open_remote_terminal({
            let ws = ws.clone();
            move |ssh_id, dir, window, cx| {
                ws.update(cx, |w, cx| w.cd_ssh_terminal(&ssh_id, &dir, window, cx));
            }
        })
        .with_follow(
            {
                let ws = ws.clone();
                move |cx| ws.read(cx).explorer_follows(cx)
            },
            move |cx| ws.update(cx, |w, cx| w.toggle_explorer_follow(cx)),
        )
    };
    let explorer = cx.new(|cx| ExplorerView::new(theme.clone(), explorer_host, tokio.clone(), cx));
    cx.subscribe_in(
        &explorer,
        window,
        |this, _, event: &ExplorerEvent, _window, cx| match event {
            ExplorerEvent::OpenDestination => {
                this.workspace
                    .update(cx, |workspace, cx| workspace.open_panel("explorer", cx));
            }
        },
    )
    .detach();

    // Project identity is authoritative; standalone falls back to the active
    // terminal's cwd and then $HOME. When the active tab is a connected SSH
    // terminal, the root is that host's remote cwd instead (`explorer_root`).
    {
        let (root, ssh_id) = workspace.read(cx).explorer_root(cx).unzip();
        explorer.update(cx, |e, cx| e.set_root_str(root, ssh_id.flatten(), cx));
    }
    cx.observe(&workspace, {
        let explorer = explorer.clone();
        move |_, workspace, cx| {
            let (root, ssh_id) = workspace.read(cx).explorer_root(cx).unzip();
            explorer.update(cx, |e, cx| {
                e.set_root_str(root, ssh_id.flatten(), cx);
                e.notify_active_file_changed(cx);
                cx.notify();
            });
        }
    })
    .detach();
    cx.observe(&workspace, {
        let git_panel = git_panel.clone();
        let git_graph = git_graph.clone();
        move |_, workspace, cx| {
            let root = workspace.read(cx).git_root(cx);
            git_panel.update(cx, |g, cx| g.set_root(root.clone(), cx));
            git_graph.update(cx, |g, cx| g.set_root(root, cx));
        }
    })
    .detach();
    {
        let root = workspace.read(cx).git_root(cx);
        git_panel.update(cx, |g, cx| g.set_root(root.clone(), cx));
        git_graph.update(cx, |g, cx| g.set_root(root, cx));
    }

    // AI live-bridge snapshot — event-driven refresh (T17-006). The command
    // queue is drained by a light background poll below.
    refresh_live_snapshot(&workspace, &explorer, &live_bridge, cx);
    cx.observe(&workspace, {
        let workspace = workspace.clone();
        let explorer = explorer.clone();
        let bridge = live_bridge.clone();
        move |_, _, cx| refresh_live_snapshot(&workspace, &explorer, &bridge, cx)
    })
    .detach();
    cx.observe(&explorer, {
        let workspace = workspace.clone();
        let explorer = explorer.clone();
        let bridge = live_bridge.clone();
        move |_, _, cx| refresh_live_snapshot(&workspace, &explorer, &bridge, cx)
    })
    .detach();
    let live_drain = cx.spawn(async move |this, cx| loop {
        cx.background_executor().timer(LIVE_DRAIN_INTERVAL).await;
        let ok = this
            .update(cx, |this, cx| {
                let cmds = this.live_bridge.drain_commands();
                if !cmds.is_empty() {
                    this.workspace.update(cx, |w, cx| {
                        for cmd in cmds {
                            w.apply_live_command(cmd, cx);
                        }
                    });
                }
            })
            .is_ok();
        if !ok {
            break;
        }
    });

    // Persist the final window geometry on close (the throttled per-render save
    // covers force-quit within the last second).
    window.on_window_should_close(cx, {
        let workspace = workspace.clone();
        move |window, cx| {
            let confirm_quit = WorkspaceSettings::try_get(cx)
                .map(|s| s.confirm_quit_with_active_sessions())
                .unwrap_or(true);
            // Vetoes the close and opens the confirmation dialog; its buttons
            // finish through `WorkspaceEvent::QuitConfirmed`.
            if workspace.update(cx, |w, cx| w.request_quit(confirm_quit, window, cx)) {
                return false;
            }
            finalize_quit(&workspace, window, cx, true);
            true
        }
    });

    // The Tabs sidebar panel is owned by `labonair-workspace` (it renders the
    // workspace tab list); composition only creates the view and forwards its
    // contribution like the other panel owners.
    let tabs_panel = cx.new(|cx| {
        labonair_workspace::tabs_panel::TabsPanel::new(workspace.clone(), theme.clone(), cx)
    });

    // Each panel owner builds its typed contribution; composition only inserts
    // the contributions into the shared workspace registry.
    let panel_contributions = [
        labonair_panel_explorer::panel_registration(&explorer, cx),
        labonair_panel_scm::panel_registration(&git_panel, cx),
        labonair_panel_snippets::panel_registration(&snippets, cx),
        labonair_workspace::tabs_panel::tabs_panel_registration(&tabs_panel, cx),
    ];
    workspace.update(cx, |workspace, _cx| {
        let registry = workspace.panel_registry_mut();
        for contribution in panel_contributions {
            registry.register(contribution);
        }
    });

    // Build the three docks from the workspace-owned layout file. The app
    // startup migration has already moved legacy Settings values there.
    let layout = labonair_workspace::layout::load();
    workspace.update(cx, |w, cx| {
        w.set_primary_dock(layout.primary_position());
        w.init_docks(&layout.docks_json(), window, cx);
        // Place / remove the Tabs panel to match `tabsLocation`.
        w.sync_tabs_in_sidebar(cx);
    });

    // Keep the Tabs panel's dock membership in sync when `tabsLocation`
    // changes at runtime, and push the live-tunable `terminal` settings
    // (scrollback depth, cursor shape/blink/interval, word separators,
    // opacity) into every open terminal pane. The generated Settings fields
    // write straight to `SettingsStore`, so the observer is what keeps these
    // live for already-open terminals.
    if cx.has_global::<labonair_settings::SettingsStore>() {
        let workspace_for_settings = workspace.clone();
        let control_composition = composition.clone();
        let control_tokio = tokio.clone();
        let control_registry = command_registry.clone();
        sync_control_server(
            &composition,
            &tokio,
            control_command_tx.clone(),
            control_command_descriptors(&control_registry, cx),
            control_keybindings(&control_registry, cx),
            cx,
        );
        cx.observe_global::<labonair_settings::SettingsStore>(move |_, cx| {
            workspace_for_settings.update(cx, |w, cx| {
                w.sync_tabs_in_sidebar(cx);
                w.reapply_terminal_settings(cx);
                cx.notify();
            });
            sync_control_server(
                &control_composition,
                &control_tokio,
                control_command_tx.clone(),
                control_command_descriptors(&control_registry, cx),
                control_keybindings(&control_registry, cx),
                cx,
            );
        })
        .detach();
    }

    // Populate the status-bar item registry, then build the `StatusBar` view.
    register_builtin_status_items(
        &workspace,
        &theme,
        &notifications,
        &updater,
        &agent_access,
        &transfers,
        &forwards_view,
        cx,
    );
    let status_bar = cx.new(|cx| StatusBar::new(workspace.clone(), theme.clone(), cx));
    let notification_toasts =
        labonair_notifications::toast_overlay_registration(&notifications, &theme, cx);

    let key_sequence_hints =
        cx.new(|cx| labonair_keymap_ui::hints::KeySequenceHints::new(theme.clone(), window, cx));

    let modal_layer = cx.new(|_| ModalLayer::new());
    let titlebar = cx.new(|cx| Titlebar::new(theme.clone(), workspace.clone(), cx));
    let drag_latch = std::rc::Rc::default();
    let chrome = labonair_workspace::window_corner::WindowChrome {
        menu: titlebar.clone().into(),
        drag_region: std::rc::Rc::new(move |element| {
            crate::window_drag::region(element, std::rc::Rc::clone(&drag_latch))
        }),
    };
    workspace.update(cx, |w, _| w.set_window_chrome(chrome));
    cx.subscribe_in(
        &titlebar,
        window,
        |this, _, event: &TitlebarEvent, window, cx| match event {
            TitlebarEvent::Settings => {
                labonair_settings_ui::open_settings_window(None, cx);
            }
            TitlebarEvent::Keymap => {
                let descriptors = this.command_registry.descriptors();
                this.workspace.update(cx, |workspace, cx| {
                    workspace.open_keymap_tab(descriptors, window, cx);
                });
            }
            TitlebarEvent::Hosts => {
                labonair_settings_ui::open_settings_window(Some("hosts"), cx);
            }
            TitlebarEvent::Palette(page) => {
                this.show_command_palette(Some(*page), window, cx);
            }
        },
    )
    .detach();

    // `git_graph` is not kept on the shell: the workspace owns the shared
    // `Entity<GitGraphView>` (via `set_git_graph`) and the CWD-feed closure
    // above captured its own clone.
    let panels = ShellPanels {
        git_panel,
        snippets,
        updater,
        command_palette,
    };

    let onboarding = crate::onboarding::Onboarding::new(
        labonair_onboarding::OnboardingServices {
            theme: theme.clone(),
            tokio: tokio.clone(),
            ssh_config,
            existing_host_names: {
                let host_manager = host_manager.clone();
                Rc::new(move |cx: &App| {
                    host_manager
                        .read(cx)
                        .picker_rows()
                        .into_iter()
                        .map(|row| row.name)
                        .collect()
                })
            },
            on_hosts_imported: {
                let host_manager = host_manager.clone();
                Rc::new(move |cx: &mut App| host_manager.update(cx, |hosts, cx| hosts.reload(cx)))
            },
        },
        labonair_filesystem::paths::data_dir().join("onboarding.json"),
    );

    // OS-notification clicks: the handler may fire off the GPUI thread, so it
    // only queues the target; a foreground poll applies it (ADR 0014).
    let os_clicks: std::sync::Arc<std::sync::Mutex<Vec<String>>> = Default::default();
    {
        let queue = os_clicks.clone();
        labonair_notifications::set_os_click_handler(move |target| {
            if let Ok(mut q) = queue.lock() {
                q.push(target);
            }
        });
        let workspace = workspace.clone();
        let handle = window.window_handle();
        cx.spawn(async move |_, cx| loop {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(250))
                .await;
            let targets: Vec<String> = os_clicks
                .lock()
                .map(|mut q| std::mem::take(&mut *q))
                .unwrap_or_default();
            for target in targets {
                let workspace = workspace.clone();
                let _ = cx.update_window(handle, |_, window, cx| {
                    window.activate_window();
                    workspace.update(cx, |ws, cx| {
                        ws.open_os_notification_target(&target, window, cx);
                    });
                });
            }
        })
        .detach();
    }

    let shell = AppShell::from_parts(
        theme,
        background,
        workspace,
        titlebar,
        panels,
        status_bar,
        notification_toasts,
        key_sequence_hints,
        command_registry,
        modal_layer,
        live_bridge,
        live_drain,
        onboarding,
        cx,
    );
    shell.start_onboarding(window, cx);
    shell
}

/// The one quit finalizer: persist the window geometry, commit the shared
/// Workspace lease (bounded) and flush queued settings writes. The stop-all
/// path releases the lease itself after stopping the host.
pub(crate) fn finalize_quit(
    workspace: &Entity<Workspace>,
    window: &Window,
    cx: &mut App,
    release_lease: bool,
) {
    if let WindowBounds::Windowed(bounds) = window.window_bounds() {
        window_state::save(bounds);
    }
    if release_lease {
        workspace.update(cx, |workspace, cx| workspace.release_shared_lease(cx));
    }
    flush_user_settings_writes();
}
