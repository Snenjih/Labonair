// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Hosts-UI-owned command execution contributions.

use std::rc::Rc;

use gpui::{App, Window};
use labonair_command_palette_core::{CommandError, CommandId, CommandResult};
use labonair_command_palette_runtime::CommandHandlerRegistry;
use labonair_command_palette_runtime::PaletteActionHandlerRegistry;
use labonair_hosts::HostOpenRequest;

/// Host operation used to open the canonical command-palette host picker;
/// `true` asks for the SFTP page.
pub type HostPickerHandler = Rc<dyn Fn(bool, &mut Window, &mut App)>;

/// Composition callback that opens a saved host for a command and reports
/// the result (unknown ids fail).
pub type HostCommandHandler = Rc<dyn Fn(HostOpenRequest, &mut Window, &mut App) -> CommandResult>;

/// Composition callback for opening a Hosts-owned connection request in the
/// active workspace. Hosts-UI owns action decoding; Workspace owns tab state.
pub type HostOpenHandler = Rc<dyn Fn(HostOpenRequest, &mut Window, &mut App)>;

/// Register `tab::NewSsh` / `tab::NewSftp`: `{host}` opens that saved host,
/// without it the Hosts picker opens.
pub fn register_picker_handlers(
    registry: &mut CommandHandlerRegistry,
    open_picker: HostPickerHandler,
    open_host: HostCommandHandler,
) {
    for (id, sftp) in [(CommandId::NewSshTab, false), (CommandId::NewSftpTab, true)] {
        let open_picker = open_picker.clone();
        let open_host = open_host.clone();
        registry
            .register_typed(id, move |args, call, window, cx| {
                if !call.target.is_empty() {
                    return Err(CommandError::unavailable(format!(
                        "`{id}` does not accept an explicit target"
                    )));
                }
                match args.get("host").and_then(serde_json::Value::as_str) {
                    Some(host) if sftp => {
                        open_host(HostOpenRequest::sftp(host.to_string()), window, cx)
                    }
                    Some(host) => open_host(HostOpenRequest::ssh(host.to_string()), window, cx),
                    None => {
                        // The picker belongs to the shell, which is busy while
                        // it dispatches this command.
                        let open_picker = open_picker.clone();
                        window.defer(cx, move |window, cx| open_picker(sftp, window, cx));
                        Ok(serde_json::Value::Null)
                    }
                }
            })
            .expect("hosts picker command handler must have a unique id");
    }
}

/// Register the dynamic Hosts submenu action. The injected callback is the
/// narrow workspace boundary; no shell feature match is required.
pub fn register_palette_action_handlers(
    registry: &mut PaletteActionHandlerRegistry,
    open_host: HostOpenHandler,
) {
    registry
        .register(
            labonair_hosts::command_provider::PALETTE_OWNER,
            move |action, window, cx| {
                let Some((host_id, sftp)) =
                    labonair_hosts::command_provider::decode_connect_host(action)
                else {
                    return false;
                };
                let request = if sftp {
                    HostOpenRequest::sftp(host_id.to_string())
                } else {
                    HostOpenRequest::ssh(host_id.to_string())
                };
                open_host(request, window, cx);
                true
            },
        )
        .expect("hosts palette action handler must have a unique owner");
}
