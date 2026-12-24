// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Native macOS menu bar + Dock context menu.
//!
//! Every menu entry is a GPUI [`Action`](gpui::Action). Command-backed entries
//! use the shared registry action; native editing and window actions keep
//! their GPUI actions.
//!
//! Enable/disable follows the app state automatically: macOS calls GPUI's
//! `validate_menu_item` on every menu open, which resolves to
//! `App::is_action_available` against the live focus dispatch tree. `AppShell`
//! only registers the `Split Pane …` / `Close Pane` handlers when the active
//! tab actually has a (splittable / split) workspace, so those items grey out
//! on their own — no explicit `set_menus` re-sync needed.
//!
//! Feature-owned commands use a generic typed GPUI action that forwards their
//! stable [`CommandId`] to the registered owner handler. The shell carries the
//! action across the keymap boundary but does not implement feature behavior.

use gpui::{
    actions, Action, App, DummyKeyboardMapper, KeyBinding, KeyBindingContextPredicate, Keystroke,
    Menu, MenuItem, OsAction,
};
use std::rc::Rc;

use labonair_commands_core::{CommandDescriptor, CommandId};
use labonair_keymap::file::EffectiveBinding;
use labonair_notifications::{notification_center, Notification};
use labonair_workspace::views::terminal::{SendKeystroke, SendText};

/// GPUI keymap action that forwards a stable registered command identity to
/// its owner-provided handler. Shell only carries the identity across GPUI's
/// action boundary; feature behavior remains with the registered owner.
#[derive(Clone, Debug, PartialEq, gpui::Action)]
#[action(namespace = labonair, no_json)]
pub struct RunCommand {
    pub command: CommandId,
    /// Arguments of the keymap binding; `null` when it has none.
    pub args: serde_json::Value,
}

actions!(
    labonair,
    [
        ClosePane,
        SplitPaneLeft,
        SplitPaneRight,
        SplitPaneUp,
        SplitPaneDown,
        TogglePaneZoom,
        Undo,
        Redo,
        Cut,
        Copy,
        Paste,
        SelectAll,
        Minimize,
        ZoomWindow,
        About,
        ShowLicense,
        ShowAdditionalTerms,
        HideApp,
        HideOthers,
        ShowAll,
        Quit,
    ]
);

const LICENSE_URL: &str = "https://github.com/Snenjih/Labonair/blob/main/LICENSE";
const ADDITIONAL_TERMS_URL: &str =
    "https://github.com/Snenjih/Labonair/blob/main/ADDITIONAL-TERMS.md";

/// Register app-global menu handlers, key bindings, the menu bar and the Dock
/// menu. Call once, after the main window is open.
pub fn init(cx: &mut App) {
    // Key bindings are applied by `AppShell` so they
    // reflect the user's persisted shortcut overrides. `AppShell`
    // is constructed before this runs, so we must not re-bind defaults here.

    cx.on_action(|_: &HideApp, cx: &mut App| cx.hide());
    cx.on_action(|_: &HideOthers, cx: &mut App| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx: &mut App| cx.unhide_other_apps());
    cx.on_action(|_: &ShowLicense, cx: &mut App| cx.open_url(LICENSE_URL));
    cx.on_action(|_: &ShowAdditionalTerms, cx: &mut App| cx.open_url(ADDITIONAL_TERMS_URL));
    cx.on_action(|_: &About, cx: &mut App| {
        notify(
            cx,
            "About Labonair",
            concat!(
                "Version ",
                env!("CARGO_PKG_VERSION"),
                " \u{2014} a native terminal, SSH & SFTP client with integrated AI. labonair.dev\n",
                "Copyright \u{a9} 2026 Snenjih. Licensed under GPL-3.0-or-later."
            ),
        )
    });
    cx.set_menus(app_menus());

    #[cfg(target_os = "macos")]
    cx.set_dock_menu(dock_menu());
}

fn notify(cx: &mut App, title: &'static str, body: &'static str) {
    notification_center(cx).update(cx, |center, cx| {
        center.push(Notification::info(title, body), cx);
    });
}

/// Rebind all key bindings from the merged `keymap.json` effective bindings
/// Called by
/// `crate::keymap_loader` at startup and on every live-reload, so an edited
/// `keymap.json` takes effect with no restart. GPUI derives the native
/// menu-item accelerator hints from the same keymap, so the menu stays in
/// sync automatically.
pub(crate) fn apply_keymap(
    cx: &mut App,
    effective: &[EffectiveBinding],
    descriptors: &[CommandDescriptor],
) {
    cx.clear_key_bindings();
    cx.bind_keys(text_input_bindings());
    cx.bind_keys(fixed_bindings());
    let (in_modes, normal): (Vec<_>, Vec<_>) = effective
        .iter()
        .cloned()
        .partition(|binding| binding.mode.is_some());
    cx.bind_keys(bindings_from_keymap(&normal, descriptors));
    // Key modes and chord hints are the keymap module's; the shell
    // only supplies the concrete actions.
    labonair_keymap_ui::modes::install(
        cx,
        keymap_entries(&normal, descriptors),
        keymap_entries(&in_modes, descriptors),
    );
}

/// Each binding that resolves to an action, with its label for the keymap
/// module's mode runtime and chord hints.
fn keymap_entries(
    effective: &[EffectiveBinding],
    descriptors: &[CommandDescriptor],
) -> Vec<labonair_keymap_ui::modes::Entry> {
    effective
        .iter()
        .filter_map(|binding| {
            let key = bindings_from_keymap(std::slice::from_ref(binding), descriptors).pop()?;
            Some(labonair_keymap_ui::modes::Entry {
                key,
                mode: binding.mode.clone(),
                exclusive: binding.exclusive,
                label: labonair_keymap::modes::binding_label(binding, descriptors.iter()),
            })
        })
        .collect()
}

/// The editing bindings of the shared `gpui-component` text input. They are
/// registered once by `gpui_component::init`, but `clear_key_bindings` above
/// drops them, which left every input without Backspace, selection, clipboard
/// and cursor movement. Context-scoped to `Input`, so they never shadow the
/// workspace keymap.
fn text_input_bindings() -> Vec<KeyBinding> {
    use gpui_component::input::{
        Backspace, Copy, Cut, Delete, DeleteToBeginningOfLine, DeleteToEndOfLine,
        DeleteToNextWordEnd, DeleteToPreviousWordStart, Enter, Escape, MoveDown, MoveEnd, MoveHome,
        MoveLeft, MoveRight, MoveToEnd, MoveToEndOfLine, MoveToNextWord, MoveToPreviousWord,
        MoveToStart, MoveToStartOfLine, MoveUp, Paste, Redo, SelectAll, SelectToEnd,
        SelectToEndOfLine, SelectToNextWordEnd, SelectToPreviousWordStart, SelectToStart,
        SelectToStartOfLine, Undo,
    };
    const INPUT: Option<&str> = Some("Input");
    vec![
        KeyBinding::new("backspace", Backspace, INPUT),
        KeyBinding::new("delete", Delete, INPUT),
        KeyBinding::new("cmd-backspace", DeleteToBeginningOfLine, INPUT),
        KeyBinding::new("cmd-delete", DeleteToEndOfLine, INPUT),
        KeyBinding::new("alt-backspace", DeleteToPreviousWordStart, INPUT),
        KeyBinding::new("alt-delete", DeleteToNextWordEnd, INPUT),
        KeyBinding::new("enter", Enter { secondary: false }, INPUT),
        KeyBinding::new("secondary-enter", Enter { secondary: true }, INPUT),
        KeyBinding::new("escape", Escape, INPUT),
        KeyBinding::new("up", MoveUp, INPUT),
        KeyBinding::new("down", MoveDown, INPUT),
        KeyBinding::new("left", MoveLeft, INPUT),
        KeyBinding::new("right", MoveRight, INPUT),
        KeyBinding::new("home", MoveHome, INPUT),
        KeyBinding::new("end", MoveEnd, INPUT),
        KeyBinding::new("cmd-left", MoveToStartOfLine, INPUT),
        KeyBinding::new("cmd-right", MoveToEndOfLine, INPUT),
        KeyBinding::new("ctrl-a", MoveToStartOfLine, INPUT),
        KeyBinding::new("ctrl-e", MoveToEndOfLine, INPUT),
        KeyBinding::new("cmd-up", MoveToStart, INPUT),
        KeyBinding::new("cmd-down", MoveToEnd, INPUT),
        KeyBinding::new("alt-left", MoveToPreviousWord, INPUT),
        KeyBinding::new("alt-right", MoveToNextWord, INPUT),
        KeyBinding::new("shift-home", SelectToStartOfLine, INPUT),
        KeyBinding::new("shift-end", SelectToEndOfLine, INPUT),
        KeyBinding::new("shift-cmd-left", SelectToStartOfLine, INPUT),
        KeyBinding::new("shift-cmd-right", SelectToEndOfLine, INPUT),
        KeyBinding::new("alt-shift-left", SelectToPreviousWordStart, INPUT),
        KeyBinding::new("alt-shift-right", SelectToNextWordEnd, INPUT),
        KeyBinding::new("cmd-shift-up", SelectToStart, INPUT),
        KeyBinding::new("cmd-shift-down", SelectToEnd, INPUT),
        KeyBinding::new("cmd-a", SelectAll, INPUT),
        KeyBinding::new("cmd-c", Copy, INPUT),
        KeyBinding::new("cmd-x", Cut, INPUT),
        KeyBinding::new("cmd-v", Paste, INPUT),
        KeyBinding::new("cmd-z", Undo, INPUT),
        KeyBinding::new("cmd-shift-z", Redo, INPUT),
    ]
}

/// Fixed / OS-reserved accelerators — never customizable, so they never go
/// through `keymap.json` at all.
fn fixed_bindings() -> Vec<KeyBinding> {
    vec![
        KeyBinding::new(
            "cmd-s",
            command_action(
                labonair_workspace::command_ids::TAB_SAVE,
                serde_json::Value::Null,
            ),
            None,
        ),
        KeyBinding::new(
            "cmd-shift-n",
            command_action(
                labonair_hosts::command_ids::NEW_SSH_TAB,
                serde_json::Value::Null,
            ),
            None,
        ),
        KeyBinding::new(
            "ctrl-cmd-f",
            command_action(
                CommandId::new("view::ToggleFullScreen"),
                serde_json::Value::Null,
            ),
            None,
        ),
        KeyBinding::new(
            "cmd-,",
            command_action(
                labonair_settings_ui::command_provider::OPEN,
                serde_json::Value::Null,
            ),
            None,
        ),
        KeyBinding::new("cmd-m", Minimize, None),
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd-h", HideApp, None),
    ]
}

fn command_action(command: CommandId, args: serde_json::Value) -> RunCommand {
    RunCommand { command, args }
}

fn command_menu_item(name: &'static str, command: CommandId) -> MenuItem {
    MenuItem::action(name, command_action(command, serde_json::Value::Null))
}

fn contextual_action_for_command(command: CommandId) -> Option<Box<dyn Action>> {
    Some(match command {
        labonair_workspace::command_ids::PANE_SPLIT_LEFT => Box::new(SplitPaneLeft),
        labonair_workspace::command_ids::PANE_SPLIT_RIGHT => Box::new(SplitPaneRight),
        labonair_workspace::command_ids::PANE_SPLIT_UP => Box::new(SplitPaneUp),
        labonair_workspace::command_ids::PANE_SPLIT_DOWN => Box::new(SplitPaneDown),
        labonair_workspace::command_ids::PANE_CLOSE => Box::new(ClosePane),
        labonair_workspace::command_ids::PANE_TOGGLE_ZOOM => Box::new(TogglePaneZoom),
        _ => return None,
    })
}

pub(crate) fn command_id_for_contextual_action(action: &dyn Action) -> Option<CommandId> {
    let action = action.as_any();
    if action.is::<SplitPaneLeft>() {
        Some(labonair_workspace::command_ids::PANE_SPLIT_LEFT)
    } else if action.is::<SplitPaneRight>() {
        Some(labonair_workspace::command_ids::PANE_SPLIT_RIGHT)
    } else if action.is::<SplitPaneUp>() {
        Some(labonair_workspace::command_ids::PANE_SPLIT_UP)
    } else if action.is::<SplitPaneDown>() {
        Some(labonair_workspace::command_ids::PANE_SPLIT_DOWN)
    } else if action.is::<ClosePane>() {
        Some(labonair_workspace::command_ids::PANE_CLOSE)
    } else if action.is::<TogglePaneZoom>() {
        Some(labonair_workspace::command_ids::PANE_TOGGLE_ZOOM)
    } else {
        None
    }
}

fn command_action_for_binding(
    binding: &EffectiveBinding,
    descriptors: &[CommandDescriptor],
) -> Option<Box<dyn Action>> {
    let command = labonair_keymap::runtime::command_among(&binding.action, descriptors.iter())?;
    let args = binding.params.clone().unwrap_or(serde_json::Value::Null);
    if args.is_null() {
        if let Some(action) = contextual_action_for_command(command) {
            return Some(action);
        }
    }
    Some(Box::new(command_action(command, args)))
}

/// The GPUI action for an argument-taking keymap action
/// (`["terminal::SendText", "..."]`). A `terminal::SendKeystroke` payload that
/// is not one valid keystroke is dropped here so a typo cannot bind nothing
/// silently — it is logged instead.
fn action_with_arg(binding: &EffectiveBinding) -> Option<Box<dyn Action>> {
    let arg = binding.arg.clone()?;
    match binding.action.as_str() {
        labonair_keymap::file::TERMINAL_SEND_TEXT => Some(Box::new(SendText { text: arg })),
        labonair_keymap::file::TERMINAL_SEND_KEYSTROKE => {
            // `Keystroke::parse` takes a space-separated string as one key, so
            // a sequence like "ctrl-a ctrl-b" must be rejected explicitly.
            let valid = Keystroke::parse(&arg)
                .map(|keystroke| !keystroke.key.contains(char::is_whitespace))
                .unwrap_or(false);
            if !valid {
                tracing::warn!(
                    keystroke = %arg,
                    "keymap.json: terminal::SendKeystroke argument is not one valid keystroke, skipping binding"
                );
                return None;
            }
            Some(Box::new(SendKeystroke { keystroke: arg }))
        }
        _ => None,
    }
}

/// Turn the merged effective keymap into real `gpui::KeyBinding`s. Every
/// keystroke token and context predicate is pre-validated with the same
/// fallible parsers GPUI itself uses internally, so the panicking
/// `KeyBinding::new` is only ever called on data already proven to parse —
/// an entry that fails validation (bad keystroke, bad context, unknown
/// action) is skipped with a `tracing::warn!` instead of crashing the app.
fn bindings_from_keymap(
    effective: &[EffectiveBinding],
    descriptors: &[CommandDescriptor],
) -> Vec<KeyBinding> {
    let mut out = Vec::with_capacity(effective.len());
    for binding in effective {
        let Some(action) = labonair_keymap_ui::modes::action_for(binding)
            .or_else(|| action_with_arg(binding))
            .or_else(|| command_action_for_binding(binding, descriptors))
        else {
            continue; // no concrete Action for this command — not key-bindable yet.
        };
        if binding
            .keystrokes
            .split_whitespace()
            .any(|token| Keystroke::parse(token).is_err())
        {
            tracing::warn!(
                keystrokes = %binding.keystrokes,
                "keymap.json: unparseable keystroke, skipping binding"
            );
            continue;
        }
        let context_predicate = match &binding.context {
            None => None,
            Some(ctx) => match KeyBindingContextPredicate::parse(ctx) {
                Ok(pred) => Some(Rc::new(pred)),
                Err(_) => {
                    tracing::warn!(context = %ctx, "keymap.json: unparseable context, skipping binding");
                    continue;
                }
            },
        };
        match KeyBinding::load(
            binding.keystrokes.as_str(),
            action,
            context_predicate,
            false,
            None,
            &DummyKeyboardMapper,
        ) {
            Ok(kb) => out.push(kb),
            Err(e) => tracing::warn!(
                keystrokes = %binding.keystrokes,
                error = ?e,
                "keymap.json: failed to load binding, skipping"
            ),
        }
    }
    out
}

/// The full menu bar.
fn app_menus() -> Vec<Menu> {
    vec![
        Menu {
            name: "Labonair".into(),
            items: vec![
                MenuItem::action("About Labonair", About),
                MenuItem::action("License\u{2026}", ShowLicense),
                MenuItem::action("Additional Terms\u{2026}", ShowAdditionalTerms),
                command_menu_item(
                    "Settings\u{2026}",
                    labonair_settings_ui::command_provider::OPEN,
                ),
                command_menu_item(
                    "Check for Updates\u{2026}",
                    CommandId::new("app::CheckForUpdates"),
                ),
                MenuItem::separator(),
                MenuItem::action("Hide Labonair", HideApp),
                MenuItem::action("Hide Others", HideOthers),
                MenuItem::action("Show All", ShowAll),
                MenuItem::separator(),
                MenuItem::action("Quit Labonair", Quit),
            ],
        },
        Menu {
            name: "File".into(),
            items: vec![
                command_menu_item(
                    "Open Project…",
                    labonair_workspace::command_ids::OPEN_PROJECT,
                ),
                command_menu_item(
                    "Return to Standalone",
                    labonair_workspace::command_ids::RETURN_TO_STANDALONE,
                ),
                command_menu_item(
                    "New Terminal Tab",
                    labonair_workspace::command_ids::TAB_NEW_TERMINAL,
                ),
                command_menu_item("New SSH Tab", labonair_hosts::command_ids::NEW_SSH_TAB),
                command_menu_item("New SFTP Tab", labonair_hosts::command_ids::NEW_SFTP_TAB),
                command_menu_item(
                    "New Editor Tab",
                    labonair_workspace::command_ids::TAB_NEW_EDITOR,
                ),
                command_menu_item("Open File…", labonair_editor::command_ids::OPEN_FILE),
                MenuItem::separator(),
                command_menu_item("Close Tab", labonair_workspace::command_ids::TAB_CLOSE),
                MenuItem::action("Close Pane", ClosePane),
            ],
        },
        Menu {
            name: "Edit".into(),
            items: vec![
                MenuItem::os_action("Undo", Undo, OsAction::Undo),
                MenuItem::os_action("Redo", Redo, OsAction::Redo),
                MenuItem::separator(),
                MenuItem::os_action("Cut", Cut, OsAction::Cut),
                MenuItem::os_action("Copy", Copy, OsAction::Copy),
                MenuItem::os_action("Paste", Paste, OsAction::Paste),
                MenuItem::os_action("Select All", SelectAll, OsAction::SelectAll),
            ],
        },
        Menu {
            name: "View".into(),
            items: vec![
                command_menu_item(
                    "Toggle Sidebar",
                    labonair_workspace::command_ids::SIDEBAR_TOGGLE,
                ),
                MenuItem::separator(),
                command_menu_item(
                    "Toggle Full Screen",
                    CommandId::new("view::ToggleFullScreen"),
                ),
            ],
        },
        Menu {
            name: "Terminal".into(),
            items: vec![
                MenuItem::action("Split Pane Left", SplitPaneLeft),
                MenuItem::action("Split Pane Right", SplitPaneRight),
                MenuItem::action("Split Pane Up", SplitPaneUp),
                MenuItem::action("Split Pane Down", SplitPaneDown),
                MenuItem::action("Close Pane", ClosePane),
                MenuItem::action("Zoom Pane", TogglePaneZoom),
                MenuItem::separator(),
                command_menu_item(
                    "Find\u{2026}",
                    labonair_workspace::command_ids::SEARCH_TOGGLE,
                ),
            ],
        },
        Menu {
            name: "Connections".into(),
            items: vec![command_menu_item(
                "Open Hosts",
                labonair_hosts::command_provider::OPEN,
            )],
        },
        Menu {
            name: "Window".into(),
            items: vec![
                MenuItem::action("Minimize", Minimize),
                MenuItem::action("Zoom", ZoomWindow),
                MenuItem::separator(),
                command_menu_item("Keymap", CommandId::new("keymap::OpenKeymap")),
                command_menu_item("Settings", labonair_settings_ui::command_provider::OPEN),
                MenuItem::separator(),
                command_menu_item("Next Tab", labonair_workspace::command_ids::TAB_NEXT),
                command_menu_item("Previous Tab", labonair_workspace::command_ids::TAB_PREV),
            ],
        },
    ]
}

/// Dock right-click menu — entries 1:1 with `dock_menu.rs`.
#[cfg(target_os = "macos")]
fn dock_menu() -> Vec<MenuItem> {
    vec![
        command_menu_item(
            "New Terminal Tab",
            labonair_workspace::command_ids::TAB_NEW_TERMINAL,
        ),
        command_menu_item("New SSH Tab", labonair_hosts::command_ids::NEW_SSH_TAB),
        MenuItem::separator(),
        command_menu_item("Open Hosts", labonair_hosts::command_provider::OPEN),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;
    use labonair_commands::{CommandServices, Commands};
    use labonair_commands_core::{
        Access, Actor, ArgKind, ArgSpec, CommandDescriptor, CommandErrorCode, CommandId,
        CommandTarget, Scope,
    };
    use serde_json::json;

    #[test]
    fn legal_links_point_at_the_default_branch() {
        for url in [LICENSE_URL, ADDITIONAL_TERMS_URL] {
            assert!(url.contains("/blob/main/"), "{url}");
        }
    }
    use std::{cell::RefCell, rc::Rc};

    /// Every default-keymap binding either resolves to a concrete `Action`
    /// and loads, or is a deliberate no-op (no menu action yet) — either way
    /// `bindings_from_keymap` must never panic.
    #[test]
    fn default_keymap_bindings_load() {
        let default =
            labonair_keymap::file::parse_keymap_jsonc(labonair_keymap::file::default_asset())
                .unwrap();
        let effective = labonair_keymap::file::merge_keymaps(&[(
            labonair_keymap::file::KeybindSource::Default,
            &default,
        )]);
        let descriptors = crate::commands::test_command_descriptors();
        let loaded = bindings_from_keymap(&effective, &descriptors);
        let unbound: Vec<_> = effective
            .iter()
            .filter(|binding| {
                action_with_arg(binding)
                    .or_else(|| command_action_for_binding(binding, &descriptors))
                    .is_none()
            })
            .map(|binding| format!("{} -> {}", binding.keystrokes, binding.action))
            .collect();
        assert!(
            unbound.is_empty(),
            "default bindings without an Action: {unbound:?}"
        );
        assert_eq!(loaded.len(), effective.len());
    }

    #[test]
    fn argument_actions_become_terminal_actions() {
        let file = labonair_keymap::file::parse_keymap_jsonc(
            r#"[{ "context": "Terminal", "bindings": {
                "cmd-l": ["terminal::SendKeystroke", "ctrl-l"],
                "shift-enter": ["terminal::SendText", "\u001b\r"],
                "cmd-j": ["terminal::SendKeystroke", "not a keystroke"]
            }}]"#,
        )
        .unwrap();
        let effective = labonair_keymap::file::merge_keymaps(&[(
            labonair_keymap::file::KeybindSource::User,
            &file,
        )]);
        let descriptors = crate::commands::test_command_descriptors();
        let loaded = bindings_from_keymap(&effective, &descriptors);
        // The invalid keystroke payload is skipped, the other two load.
        assert_eq!(loaded.len(), 2);
        assert_eq!(
            action_with_arg(&effective[0]).unwrap().name(),
            SendKeystroke::name_for_type()
        );
        assert_eq!(
            action_with_arg(&effective[1]).unwrap().name(),
            SendText::name_for_type()
        );
    }

    #[gpui::test]
    fn a_binding_with_arguments_dispatches_the_command_with_them(cx: &mut TestAppContext) {
        let file = labonair_keymap::file::parse_keymap_jsonc(
            r#"[{ "bindings": { "cmd-j": ["test::AcceptArgs", { "count": 7 }] } }]"#,
        )
        .unwrap();
        let effective = labonair_keymap::file::merge_keymaps(&[(
            labonair_keymap::file::KeybindSource::User,
            &file,
        )]);
        let id = CommandId::new("test::AcceptArgs");
        let descriptor = CommandDescriptor::new(id, "Accept Args", "Test")
            .with_access(Access::Change)
            .with_scope(Scope::App)
            .with_arg(ArgSpec::required("count", ArgKind::Integer, "Count"));
        let received_args = Rc::new(RefCell::new(None));
        let handler_args = received_args.clone();
        let mut commands = Commands::default();
        commands
            .register(
                descriptor.clone(),
                Rc::new(move |call, _| {
                    *handler_args.borrow_mut() = Some(call.args);
                    gpui::Task::ready(Ok(serde_json::Value::Null))
                }),
            )
            .expect("command registers");
        let action = command_action_for_binding(&effective[0], &[descriptor])
            .expect("registered command binding");
        let run = action
            .as_any()
            .downcast_ref::<RunCommand>()
            .expect("generic command action");
        assert_eq!(run.args, json!({"count": 7}));
        let command = run.command;
        let args = run.args.clone();
        let (sender, receiver) = std::sync::mpsc::channel();
        cx.update(|cx| {
            cx.set_global(commands);
            cx.set_global(CommandServices::default());
            let task = labonair_commands::dispatch(
                cx,
                command,
                args,
                Actor::User,
                CommandTarget::default(),
            );
            cx.spawn(async move |_| {
                let _ = sender.send(task.await);
            })
            .detach();
        });
        cx.run_until_parked();
        assert_eq!(
            receiver.try_recv().expect("command completed").unwrap(),
            serde_json::Value::Null
        );
        assert_eq!(*received_args.borrow(), Some(json!({"count": 7})));
    }

    #[test]
    fn unresolvable_action_is_skipped_not_panicking() {
        let file = labonair_keymap::file::parse_keymap_jsonc(
            r#"[{ "bindings": { "cmd-shift-y": "bogus::DoesNotExist" } }]"#,
        )
        .unwrap();
        let effective = labonair_keymap::file::merge_keymaps(&[(
            labonair_keymap::file::KeybindSource::User,
            &file,
        )]);
        let descriptors = crate::commands::test_command_descriptors();
        assert!(bindings_from_keymap(&effective, &descriptors).is_empty());
    }

    #[test]
    fn owner_registered_editor_commands_load_through_the_generic_action() {
        let descriptors = labonair_editor::command_provider::EditorCommandProvider.commands();
        let effective = labonair_keymap::runtime::defaults_from_descriptors(descriptors.iter())
            .into_iter()
            .map(|binding| EffectiveBinding {
                params: None,
                keystrokes: binding.keystrokes,
                action: binding.command.action_name().to_owned(),
                arg: None,
                context: binding
                    .context
                    .map(labonair_keymap::runtime::context_name)
                    .map(str::to_owned),
                source: labonair_keymap::file::KeybindSource::Default,
                source_line: None,
                mode: None,
                exclusive: false,
            })
            .collect::<Vec<_>>();
        let loaded = bindings_from_keymap(&effective, &descriptors);
        assert_eq!(loaded.len(), effective.len());

        let select_line = effective
            .iter()
            .find(|binding| {
                binding.action == labonair_editor::command_ids::SELECT_LINE.action_name()
            })
            .expect("Select Line binding");
        let action = command_action_for_binding(select_line, &descriptors)
            .expect("registered command action");
        assert_eq!(action.name(), RunCommand::name_for_type());
        assert!(command_action_for_binding(select_line, &[]).is_none());
    }

    #[test]
    fn editor_names_bind_through_the_registry() {
        let descriptors = labonair_editor::command_provider::EditorCommandProvider.commands();
        assert_eq!(
            labonair_keymap::runtime::command_among("editor::SelectLine", descriptors.iter()),
            Some(labonair_editor::command_ids::SELECT_LINE)
        );
    }

    #[test]
    fn menu_bar_matches_reference_structure() {
        let menus = app_menus();
        let names: Vec<_> = menus.iter().map(|m| m.name.as_ref()).collect();
        assert_eq!(
            names,
            [
                "Labonair",
                "File",
                "Edit",
                "View",
                "Terminal",
                "Connections",
                "Window",
            ]
        );
        // GPUI wires the live window list into a submenu named exactly "Window".
        assert!(menus.iter().any(|m| m.name.as_ref() == "Window"));
    }

    #[gpui::test]
    fn a_binding_for_a_window_command_without_a_window_reports_unavailable(
        cx: &mut TestAppContext,
    ) {
        let id = CommandId::new("test::WindowCommand");
        let descriptor = CommandDescriptor::new(id, "Window Command", "Test")
            .with_access(Access::Change)
            .with_scope(Scope::Window);
        let file = labonair_keymap::file::parse_keymap_jsonc(
            r#"[{ "bindings": { "cmd-j": "test::WindowCommand" } }]"#,
        )
        .unwrap();
        let effective = labonair_keymap::file::merge_keymaps(&[(
            labonair_keymap::file::KeybindSource::User,
            &file,
        )]);
        let action = command_action_for_binding(&effective[0], std::slice::from_ref(&descriptor))
            .expect("registered window command binding");
        let run = action
            .as_any()
            .downcast_ref::<RunCommand>()
            .expect("generic command action");
        let command = run.command;
        let args = run.args.clone();
        let mut commands = Commands::default();
        commands
            .register(
                descriptor,
                Rc::new(|_, _| gpui::Task::ready(Ok(serde_json::Value::Null))),
            )
            .expect("command registers");
        let (sender, receiver) = std::sync::mpsc::channel();
        cx.update(|cx| {
            cx.set_global(commands);
            cx.set_global(CommandServices::default());
            let task = labonair_commands::dispatch(
                cx,
                command,
                args,
                Actor::User,
                CommandTarget::default(),
            );
            cx.spawn(async move |_| {
                let _ = sender.send(task.await);
            })
            .detach();
        });
        cx.run_until_parked();
        assert_eq!(
            receiver
                .try_recv()
                .expect("dispatch completed")
                .expect_err("window scope needs a window")
                .code,
            CommandErrorCode::Unavailable
        );
    }

    #[test]
    fn every_menu_item_points_to_a_registered_command() {
        let mut descriptors = crate::commands::test_command_descriptors();
        descriptors.extend([
            labonair_keymap::command_provider::open_descriptor(),
            labonair_updater_ui::command_provider::command_descriptor(),
            crate::shell_commands::full_screen_descriptor(),
        ]);
        let ids = descriptors
            .iter()
            .map(|descriptor| descriptor.id)
            .collect::<std::collections::HashSet<_>>();
        for menu in app_menus() {
            assert_menu_items_registered(&menu.items, &ids);
        }
        #[cfg(target_os = "macos")]
        assert_menu_items_registered(&dock_menu(), &ids);
    }

    fn assert_menu_items_registered(
        items: &[MenuItem],
        ids: &std::collections::HashSet<CommandId>,
    ) {
        for item in items {
            match item {
                MenuItem::Action { name, action, .. } => {
                    let action = action.as_ref();
                    let command = action
                        .as_any()
                        .downcast_ref::<RunCommand>()
                        .map(|run| run.command)
                        .or_else(|| command_id_for_contextual_action(action));
                    if let Some(command) = command {
                        assert!(
                            ids.contains(&command),
                            "menu item {name} has no descriptor for {command}"
                        );
                    } else {
                        assert!(
                            is_native_menu_action(action),
                            "menu item {name} has an unregistered action"
                        );
                    }
                }
                MenuItem::Submenu(menu) => assert_menu_items_registered(&menu.items, ids),
                MenuItem::Separator | MenuItem::SystemMenu(_) => {}
            }
        }
    }

    fn is_native_menu_action(action: &dyn Action) -> bool {
        action.as_any().is::<About>()
            || action.as_any().is::<ShowLicense>()
            || action.as_any().is::<ShowAdditionalTerms>()
            || action.as_any().is::<HideApp>()
            || action.as_any().is::<HideOthers>()
            || action.as_any().is::<ShowAll>()
            || action.as_any().is::<Quit>()
            || action.as_any().is::<Minimize>()
            || action.as_any().is::<ZoomWindow>()
            || action.as_any().is::<Undo>()
            || action.as_any().is::<Redo>()
            || action.as_any().is::<Cut>()
            || action.as_any().is::<Copy>()
            || action.as_any().is::<Paste>()
            || action.as_any().is::<SelectAll>()
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn dock_menu_has_reference_entries() {
        assert_eq!(dock_menu().len(), 4);
    }
}
