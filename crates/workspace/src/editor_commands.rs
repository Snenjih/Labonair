// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Editor commands registered at the Workspace boundary for editor target resolution.

use gpui::Entity;
use labonair_commands::Commands;
use labonair_commands_core::{
    Actor, CommandDescriptor, CommandError, CommandId, CommandRegistryError, CommandResult,
};
use serde_json::Value;

use crate::pane_commands::workspace_handler;
use crate::{EditorCommandDispatchResult, Workspace};

pub(crate) fn command_descriptors() -> Vec<CommandDescriptor> {
    labonair_editor::command_provider::executable_command_descriptors()
}

pub(crate) fn register_editor_commands(
    commands: &mut Commands,
    workspace: &Entity<Workspace>,
) -> Result<(), CommandRegistryError> {
    for descriptor in command_descriptors() {
        let id = descriptor.id;
        commands.register(descriptor, editor_handler(workspace, id))?;
    }
    Ok(())
}

fn editor_handler(workspace: &Entity<Workspace>, id: CommandId) -> labonair_commands::Handler {
    workspace_handler(workspace, move |workspace, call, cx| {
        let pane = call
            .target
            .pane
            .as_deref()
            .ok_or_else(|| CommandError::no_target("no editor in the active tab"))?;
        if let Some(invocation) =
            labonair_editor::command_provider::invocation_for_command(id, &call.args)?
        {
            if matches!(
                invocation,
                labonair_editor::command_provider::EditorCommandInvocation::GoToLinePrompt
            ) && call.actor == Actor::Automation
            {
                return Err(CommandError::bad_args("missing required argument `line`"));
            }
            let dispatched = workspace.dispatch_editor_invocation(invocation, pane, cx)?;
            return editor_dispatch_result(dispatched);
        }
        let dispatched = workspace.dispatch_editor_command(id, pane, cx)?;
        editor_dispatch_result(dispatched)
    })
}

fn editor_dispatch_result(result: EditorCommandDispatchResult) -> CommandResult {
    match result {
        EditorCommandDispatchResult::Forwarded => Ok(Value::Null),
        EditorCommandDispatchResult::NoActiveEditor => {
            Err(CommandError::no_target("no editor in the active tab"))
        }
        EditorCommandDispatchResult::Position(position) => Ok(serde_json::json!({
            "line": position.line + 1,
            "column": position.column + 1,
        })),
        EditorCommandDispatchResult::Unsupported(id) => Err(CommandError::unavailable(format!(
            "editor does not support `{id}`"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{editor_dispatch_result, EditorCommandDispatchResult};
    use gpui::TestAppContext;
    use labonair_commands_core::{Actor, CommandErrorCode, CommandId, CommandTarget};
    use serde_json::Value;

    use crate::command_test_support::{active_tab, install, on_pane, open_terminal, run};
    use crate::test_fixture::Fixture;

    fn editor_pane_for_path(
        fixture: &Fixture,
        cx: &mut gpui::VisualTestContext,
        path: &Path,
    ) -> (u64, String) {
        fixture.workspace.read_with(cx, |workspace, cx| {
            let slot = workspace
                .editors
                .iter()
                .find_map(|(slot, editor)| {
                    (editor.read(cx).path().as_deref() == Some(path)).then_some(*slot)
                })
                .expect("editor slot for path");
            let pane = workspace
                .pane_candidates(cx)
                .into_iter()
                .find(|candidate| workspace.editor_slot_of_pane(candidate.pane) == Some(slot))
                .expect("pane for editor slot");
            (slot, pane.id.expect("public pane id for editor"))
        })
    }

    fn open_file(fixture: &Fixture, cx: &mut gpui::VisualTestContext, path: &Path) {
        fixture.workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_file(path.to_string_lossy().into_owned(), false, window, cx)
        });
        fixture.wait(cx, "the editor file", |workspace, cx| {
            workspace
                .editors
                .values()
                .any(|editor| editor.read(cx).path().as_deref() == Some(path))
        });
    }

    #[gpui::test]
    fn editor_command_without_an_editor_is_no_target(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        open_terminal(&fixture, cx);
        let error = run(
            cx,
            labonair_editor::command_ids::DUPLICATE_LINES,
            Value::Null,
            Actor::Automation,
            CommandTarget::default(),
        )
        .expect_err("terminal tab has no editor");
        assert_eq!(error.code, CommandErrorCode::NoTarget);
        assert_eq!(error.message, "no editor in the active tab");
    }

    #[gpui::test]
    fn editor_command_with_an_explicit_pane_acts_on_that_editor(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        let first = fixture.root.join("first.txt");
        let second = fixture.root.join("second.txt");
        std::fs::write(&first, "first line\n").expect("first file");
        std::fs::write(&second, "second line\n").expect("second file");
        open_file(&fixture, cx, &first);
        open_file(&fixture, cx, &second);
        let (first_slot, first_pane) = editor_pane_for_path(&fixture, cx, &first);
        let (second_slot, _) = editor_pane_for_path(&fixture, cx, &second);
        let active = active_tab(&fixture, cx);

        assert_eq!(
            run(
                cx,
                labonair_editor::command_ids::DUPLICATE_LINES,
                Value::Null,
                Actor::Automation,
                on_pane(&first_pane),
            ),
            Ok(Value::Null)
        );
        fixture.workspace.read_with(cx, |workspace, cx| {
            assert!(workspace.editor_unsaved(first_slot, cx));
            assert!(!workspace.editor_unsaved(second_slot, cx));
            assert_eq!(workspace.tabs.read(cx).active_id(), active);
        });
    }

    #[gpui::test]
    fn editor_command_on_a_terminal_pane_is_unavailable(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        open_terminal(&fixture, cx);
        let pane = crate::command_test_support::focused_pane(&fixture, cx);
        let pane = crate::command_test_support::public_id(&fixture, cx, pane);
        let error = run(
            cx,
            labonair_editor::command_ids::DUPLICATE_LINES,
            Value::Null,
            Actor::Automation,
            on_pane(&pane),
        )
        .expect_err("terminal pane is not an editor");
        assert_eq!(error.code, CommandErrorCode::Unavailable);
    }

    #[gpui::test]
    fn editor_command_on_a_remote_editor_of_a_blocked_host_is_denied(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &["remote-host"], &["remote-host"]);
        let local = fixture.root.join("remote.txt");
        std::fs::write(&local, "remote line\n").expect("remote file");
        fixture.workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_remote_edit(
                "session".into(),
                "/srv/remote.txt".into(),
                "remote-host".into(),
                local.to_string_lossy().into_owned(),
                window,
                cx,
            )
        });
        fixture.wait(cx, "the remote editor", |workspace, cx| {
            workspace
                .editors
                .values()
                .any(|editor| editor.read(cx).path().is_some())
        });
        let error = run(
            cx,
            labonair_editor::command_ids::DUPLICATE_LINES,
            Value::Null,
            Actor::Automation,
            CommandTarget::default(),
        )
        .expect_err("blocked remote editor is denied");
        assert_eq!(error.code, CommandErrorCode::Denied);
    }

    #[gpui::test]
    fn editor_set_language_with_an_unknown_language_is_bad_args(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        let path = fixture.root.join("language.txt");
        std::fs::write(&path, "text\n").expect("editor file");
        open_file(&fixture, cx, &path);
        let (_, pane) = editor_pane_for_path(&fixture, cx, &path);

        let error = run(
            cx,
            labonair_editor::command_ids::SET_LANGUAGE,
            serde_json::json!({"language": "unknown-language"}),
            Actor::Automation,
            on_pane(&pane),
        )
        .expect_err("unknown language is invalid");

        assert_eq!(error.code, CommandErrorCode::BadArgs);
    }

    #[gpui::test]
    fn editor_set_language_changes_the_language(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        let path = fixture.root.join("language.txt");
        std::fs::write(&path, "text\n").expect("editor file");
        open_file(&fixture, cx, &path);
        let (_, pane) = editor_pane_for_path(&fixture, cx, &path);

        assert_eq!(
            run(
                cx,
                labonair_editor::command_ids::SET_LANGUAGE,
                serde_json::json!({"language": "python"}),
                Actor::Automation,
                on_pane(&pane),
            ),
            Ok(Value::Null)
        );
        fixture.workspace.read_with(cx, |workspace, cx| {
            let editor = workspace
                .editors
                .values()
                .find(|editor| editor.read(cx).path().as_deref() == Some(path.as_path()))
                .expect("editor for file");
            assert_eq!(
                editor.read(cx).language_picker().current,
                labonair_editor::Language::Python
            );
        });
    }

    #[gpui::test]
    fn editor_go_to_line_clamps_to_the_last_line_and_returns_the_position(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        let path = fixture.root.join("lines.txt");
        std::fs::write(&path, "first\nsecond\nthird").expect("editor file");
        open_file(&fixture, cx, &path);
        let (_, pane) = editor_pane_for_path(&fixture, cx, &path);

        assert_eq!(
            run(
                cx,
                labonair_editor::command_ids::GO_TO_LINE,
                serde_json::json!({"line": 99, "column": 99}),
                Actor::Automation,
                on_pane(&pane),
            ),
            Ok(serde_json::json!({"line": 3, "column": 6}))
        );
    }

    #[gpui::test]
    fn close_requested_dispatches_tab_close(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        let path = fixture.root.join("close.txt");
        std::fs::write(&path, "clean\n").expect("editor file");
        open_file(&fixture, cx, &path);
        let tab = active_tab(&fixture, cx);
        let editor = fixture.workspace.read_with(cx, |workspace, cx| {
            workspace
                .editors
                .values()
                .find(|editor| editor.read(cx).path().as_deref() == Some(path.as_path()))
                .cloned()
                .expect("editor for file")
        });

        editor.update(cx, |_, cx| {
            cx.emit(labonair_editor_ui::EditorEvent::CloseRequested)
        });
        fixture.wait(cx, "the closed editor tab", |workspace, cx| {
            workspace.tabs.read(cx).get(tab).is_none()
        });
    }

    #[test]
    fn unsupported_editor_command_is_unavailable() {
        let error = editor_dispatch_result(EditorCommandDispatchResult::Unsupported(
            CommandId::new("editor::Unsupported"),
        ))
        .expect_err("unsupported editor command");
        assert_eq!(error.code, CommandErrorCode::Unavailable);
    }
}
