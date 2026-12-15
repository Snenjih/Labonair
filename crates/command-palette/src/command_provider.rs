// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Commands owned by the command-palette module.
//!
//! The palette UI does not know how the application presents its modal. The
//! composition root injects that small host operation while this module keeps
//! ownership of the palette command identity, its descriptors and its
//! registration.

use std::rc::Rc;

use gpui::{App, AppContext, Task, Window};
use labonair_commands::{Commands, Handler};
use labonair_commands_core::{
    Access, Actor, ArgKind, ArgSpec, CommandDescriptor, CommandError, CommandIcon, CommandId,
    CommandRegistryError, CommandResult, Scope,
};
use serde_json::Value;

/// Host operation used to show or hide the command-palette modal.
pub type ToggleHandler = Rc<dyn Fn(&mut Window, &mut App)>;
/// Host operation that clears both command-palette history files.
pub type ClearHistoryHandler = Rc<dyn Fn(&mut Window, &mut App)>;
/// Host operation that opens a page from the current palette snapshot.
pub type OpenPageHandler = Rc<dyn Fn(&str, &mut Window, &mut App) -> Result<(), CommandError>>;

#[derive(Clone)]
pub struct PaletteHandlers {
    pub toggle: ToggleHandler,
    pub open_page: OpenPageHandler,
    pub clear_history: ClearHistoryHandler,
}

/// The palette toggle (`Cmd-P`).
pub const TOGGLE: CommandId = CommandId::new("command_palette::Toggle");
pub use labonair_command_palette_core::command_ids::OPEN_PAGE;

/// Stable palette-owned identity for the history-clear action.
pub const CLEAR_HISTORY_COMMAND_ID: CommandId = CommandId::new("command_palette::ClearHistory");

pub fn toggle_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(TOGGLE, "Open Command Palette", "Application")
        .with_default_binding("cmd-p", None)
        .with_icon(CommandIcon::Command)
        .with_access(Access::Change)
        .with_scope(Scope::Window)
}

pub fn clear_history_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(
        CLEAR_HISTORY_COMMAND_ID,
        "Clear Command Palette History",
        "Settings",
    )
    .with_search_terms(&["clear recent commands", "forget command history"])
    .with_icon(CommandIcon::Trash)
    .with_access(Access::Change)
    .with_scope(Scope::App)
}

pub fn open_page_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(OPEN_PAGE, "Open Command Palette Page", "Application")
        .with_arg(ArgSpec::required(
            "page",
            ArgKind::String,
            "Stable id of a registered command-palette page",
        ))
        .with_search_terms(&["palette page", "open picker"])
        .with_icon(CommandIcon::Command)
        .with_access(Access::Change)
        .with_scope(Scope::Window)
}

/// Register the palette commands. The host operations run on the main window,
/// which the dispatcher passes in the call.
pub fn register_commands(
    commands: &mut Commands,
    handlers: PaletteHandlers,
) -> Result<(), CommandRegistryError> {
    let PaletteHandlers {
        toggle,
        open_page,
        clear_history,
    } = handlers;
    commands.register(toggle_descriptor(), in_window(toggle))?;
    commands.register(open_page_descriptor(), open_page_in_window(open_page))?;
    commands.register(clear_history_descriptor(), in_window(clear_history))
}

fn open_page_in_window(operation: OpenPageHandler) -> Handler {
    Rc::new(move |call, cx| {
        if call.actor == Actor::Automation {
            return Task::ready(Err(CommandError::unavailable(
                "command-palette pages can only be opened by a user",
            )));
        }
        let Some(page) = call.args.get("page").and_then(Value::as_str) else {
            return Task::ready(Err(CommandError::bad_args(
                "command-palette page id is required",
            )));
        };
        let result = call
            .window
            .ok_or_else(|| CommandError::unavailable("no window available"))
            .and_then(|window| {
                cx.update_window(window, |_, window, cx| operation(page, window, cx))
                    .map_err(|_| CommandError::unavailable("the window is gone"))?
            })
            .map(|()| Value::Null);
        Task::ready(result)
    })
}

fn in_window(operation: ToggleHandler) -> Handler {
    Rc::new(move |call, cx| {
        let operation = operation.clone();
        let result: CommandResult = call
            .window
            .ok_or_else(|| CommandError::unavailable("no window available"))
            .and_then(|window| {
                cx.update_window(window, |_, window, cx| operation(window, cx))
                    .map_err(|_| CommandError::unavailable("the window is gone"))
            })
            .map(|()| Value::Null);
        Task::ready(result)
    })
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use gpui::{App, TestAppContext};
    use labonair_commands::{CommandServices, HostAccessSource};
    use labonair_commands_core::{Actor, CommandErrorCode, CommandTarget, HostAccess};
    use serde_json::json;

    use super::*;

    struct UnrestrictedHostAccess;

    impl HostAccessSource for UnrestrictedHostAccess {
        fn snapshot(&self, _cx: &App) -> Task<Result<HostAccess, String>> {
            Task::ready(Ok(HostAccess::unrestricted()))
        }
    }

    fn install(cx: &mut TestAppContext, open_page: OpenPageHandler) {
        let window = cx
            .add_empty_window()
            .update(|window, _| window.window_handle());
        let handlers = PaletteHandlers {
            toggle: Rc::new(|_, _| {}),
            open_page,
            clear_history: Rc::new(|_, _| {}),
        };
        cx.update(|cx| {
            let mut commands = Commands::default();
            assert!(register_commands(&mut commands, handlers).is_ok());
            cx.set_global(commands);
            cx.set_global(CommandServices {
                main_window: Some(window),
                host_access: Some(Rc::new(UnrestrictedHostAccess)),
                ..Default::default()
            });
        });
    }

    fn run(cx: &mut TestAppContext, actor: Actor, args: Value) -> CommandResult {
        let (sender, receiver) = std::sync::mpsc::channel();
        cx.update(|cx| {
            let task =
                labonair_commands::dispatch(cx, OPEN_PAGE, args, actor, CommandTarget::default());
            cx.spawn(async move |_| {
                let _ = sender.send(task.await);
            })
            .detach();
        });
        cx.run_until_parked();
        receiver.try_recv().expect("command answered")
    }

    #[gpui::test]
    fn open_page_dispatches_to_the_host(cx: &mut TestAppContext) {
        let opened = Rc::new(RefCell::new(Vec::new()));
        let record = opened.clone();
        install(
            cx,
            Rc::new(move |page, _, _| {
                record.borrow_mut().push(page.to_string());
                Ok(())
            }),
        );

        assert_eq!(
            run(cx, Actor::User, json!({"page": "editor-language"}))
                .expect("page command succeeds"),
            Value::Null
        );
        assert_eq!(&*opened.borrow(), &["editor-language"]);
    }

    #[gpui::test]
    fn open_page_for_automation_is_unavailable(cx: &mut TestAppContext) {
        let called = Rc::new(std::cell::Cell::new(false));
        let record = called.clone();
        install(
            cx,
            Rc::new(move |_, _, _| {
                record.set(true);
                Ok(())
            }),
        );

        let error = run(cx, Actor::Automation, json!({"page": "editor-language"}))
            .expect_err("automation cannot open palette pages");
        assert_eq!(error.code, CommandErrorCode::Unavailable);
        assert!(!called.get());
    }
}
