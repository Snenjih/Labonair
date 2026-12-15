// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Workspace, tab and pane queries exposed through the command registry.

use gpui::{Context, Entity};
use labonair_commands::{Call, Commands};
use labonair_commands_core::{
    Access, ArgKind, ArgSpec, CommandDescriptor, CommandError, CommandRegistryError, CommandResult,
    ResultSchema, Scope,
};
use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::command_exec::{space_public, tab_public};
use crate::command_ids;
use crate::pane_commands::workspace_handler;
use crate::Workspace;

const DEFAULT_CAPTURE_LINES: u64 = 200;
const MAX_CAPTURE_LINES: u64 = 10_000;

#[derive(Deserialize)]
struct CaptureArgs {
    lines: Option<u64>,
    #[serde(default)]
    trim: bool,
}

fn space_row() -> ResultSchema {
    ResultSchema::object([
        ("id", ResultSchema::string()),
        ("name", ResultSchema::string()),
        ("active", ResultSchema::boolean()),
        ("loaded", ResultSchema::boolean()),
        ("participants", ResultSchema::integer()),
        ("tabCount", ResultSchema::integer()),
    ])
}

fn tab_row() -> ResultSchema {
    ResultSchema::object_with_optional(
        [
            ("id", ResultSchema::string()),
            ("space", ResultSchema::nullable_string()),
            ("label", ResultSchema::string()),
            ("kind", ResultSchema::string()),
            ("active", ResultSchema::boolean()),
        ],
        [
            ("cwd", ResultSchema::nullable_string()),
            ("processTitle", ResultSchema::nullable_string()),
        ],
    )
}

fn pane_row() -> ResultSchema {
    ResultSchema::object([
        ("id", ResultSchema::string()),
        ("space", ResultSchema::string()),
        ("tab", ResultSchema::string()),
        ("label", ResultSchema::nullable_string()),
        ("focused", ResultSchema::boolean()),
        ("kind", ResultSchema::string()),
    ])
}

fn pane_get_row() -> ResultSchema {
    ResultSchema::object_with_optional(
        [
            ("id", ResultSchema::string()),
            ("space", ResultSchema::string()),
            ("tab", ResultSchema::nullable_string()),
            ("label", ResultSchema::nullable_string()),
            ("focused", ResultSchema::boolean()),
            ("kind", ResultSchema::string()),
        ],
        [
            ("cwd", ResultSchema::nullable_string()),
            ("processTitle", ResultSchema::nullable_string()),
        ],
    )
}

fn space_list_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(command_ids::SPACE_LIST, "Space: List", "Automation")
        .without_palette_row()
        .with_access(Access::Read)
        .with_scope(Scope::App)
        .with_result(ResultSchema::array(space_row()))
}

fn tab_list_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(command_ids::TAB_LIST, "Tab: List", "Automation")
        .without_palette_row()
        .with_access(Access::Read)
        .with_scope(Scope::App)
        .with_result(ResultSchema::array(tab_row()))
}

fn pane_list_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(command_ids::PANE_LIST, "Pane: List", "Automation")
        .without_palette_row()
        .with_access(Access::Read)
        .with_scope(Scope::App)
        .with_result(ResultSchema::array(pane_row()))
}

fn pane_get_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(command_ids::PANE_GET, "Pane: Get", "Automation")
        .without_palette_row()
        .with_access(Access::Read)
        .with_scope(Scope::Pane)
        .target_required()
        .with_result(pane_get_row())
}

fn pane_capture_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(command_ids::PANE_CAPTURE, "Pane: Capture", "Automation")
        .without_palette_row()
        .with_arg(ArgSpec::optional(
            "lines",
            ArgKind::Integer,
            "Number of recent lines to capture, from 1 to 10000 (default 200)",
        ))
        .with_arg(ArgSpec::optional(
            "trim",
            ArgKind::Boolean,
            "Remove blank lines from both ends of the capture",
        ))
        .with_access(Access::Read)
        .with_scope(Scope::Terminal)
        .with_result(ResultSchema::object([
            ("pane", ResultSchema::string()),
            ("lines", ResultSchema::array(ResultSchema::string())),
            ("text", ResultSchema::string()),
        ]))
}

pub(crate) fn command_descriptors() -> Vec<CommandDescriptor> {
    vec![
        space_list_descriptor(),
        tab_list_descriptor(),
        pane_list_descriptor(),
        pane_get_descriptor(),
        pane_capture_descriptor(),
    ]
}

pub(crate) fn register_commands(
    commands: &mut Commands,
    workspace: &Entity<Workspace>,
) -> Result<(), CommandRegistryError> {
    commands.register(
        space_list_descriptor(),
        workspace_handler(workspace, |workspace, _, cx| {
            let active = workspace.spaces.read(cx).active_id();
            let tabs = workspace.tabs.read(cx);
            let spaces = workspace.spaces.read(cx);
            Ok(Value::Array(
                spaces
                    .spaces()
                    .iter()
                    .map(|space| {
                        json!({
                            "id": space_public(space.shared_id),
                            "name": space.name,
                            "active": space.id == active,
                            "loaded": space.loaded,
                            "participants": space.participants,
                            "tabCount": tabs.tabs_in_space(space.id).len()
                        })
                    })
                    .collect(),
            ))
        }),
    )?;
    commands.register(
        tab_list_descriptor(),
        workspace_handler(workspace, |workspace, call, cx| {
            let active = workspace.tabs.read(cx).active_id();
            let tabs = workspace.tabs.read(cx);
            let spaces = workspace.spaces.read(cx);
            Ok(Value::Array(
                tabs.tabs()
                    .iter()
                    .map(|tab| {
                        let host_data_allowed = tab_host_data_allowed(
                            workspace,
                            tab.id,
                            tab.data.host_id.as_deref(),
                            call,
                            cx,
                        );
                        let mut row = Map::new();
                        row.insert("id".into(), json!(tab_public(tab.shared_id)));
                        row.insert(
                            "space".into(),
                            spaces
                                .get(tab.space_id)
                                .map(|space| json!(space_public(space.shared_id)))
                                .unwrap_or(Value::Null),
                        );
                        let label = if host_data_allowed {
                            tab.label()
                        } else {
                            tab.custom_title
                                .clone()
                                .unwrap_or_else(|| tab.title.clone())
                        };
                        row.insert("label".into(), json!(label));
                        row.insert("kind".into(), json!(format!("{:?}", tab.kind)));
                        row.insert("active".into(), json!(tab.id == active));
                        if host_data_allowed {
                            row.insert("cwd".into(), json!(tab.data.cwd));
                            row.insert("processTitle".into(), json!(tab.data.process_title));
                        }
                        Value::Object(row)
                    })
                    .collect(),
            ))
        }),
    )?;
    commands.register(
        pane_list_descriptor(),
        workspace_handler(workspace, |workspace, _, cx| {
            Ok(Value::Array(
                workspace
                    .pane_candidates(cx)
                    .into_iter()
                    .map(|candidate| {
                        let id = workspace.public_pane_id(candidate.pane);
                        let kind = if workspace.panes.ssh(candidate.pane).is_some() {
                            "ssh"
                        } else {
                            "local"
                        };
                        json!({
                            "id": id,
                            "space": candidate.space,
                            "tab": candidate.tab,
                            "label": candidate.label,
                            "focused": candidate.focused,
                            "kind": kind
                        })
                    })
                    .collect(),
            ))
        }),
    )?;
    commands.register(
        pane_get_descriptor(),
        workspace_handler(workspace, |workspace, call, cx| {
            pane_get(workspace, call, cx)
        }),
    )?;
    commands.register(
        pane_capture_descriptor(),
        workspace_handler(workspace, |workspace, call, cx| {
            pane_capture(workspace, call, cx)
        }),
    )?;
    Ok(())
}

fn tab_host_data_allowed(
    workspace: &Workspace,
    tab: u64,
    data_host: Option<&str>,
    call: &Call,
    cx: &Context<Workspace>,
) -> bool {
    workspace
        .tab_pane_ids(tab)
        .into_iter()
        .filter_map(|pane| workspace.host_behind_pane(pane, cx))
        .chain(data_host.map(str::to_owned))
        .all(|host| call.hosts.allows(&host))
}

fn pane_get(workspace: &mut Workspace, call: &Call, cx: &mut Context<Workspace>) -> CommandResult {
    let pane_id = call
        .target
        .pane
        .as_deref()
        .ok_or_else(|| CommandError::no_target("pane.get requires target.pane"))?;
    let (tab, pane) = workspace.pane_with_public_id(pane_id, cx)?;
    let candidate = workspace
        .pane_candidates(cx)
        .into_iter()
        .find(|candidate| candidate.pane == pane)
        .ok_or_else(|| CommandError::no_target("no pane matches the target"))?;
    let ssh = workspace.panes.ssh(pane).is_some();
    let (cwd, process_title) = workspace
        .panes
        .terminal(pane)
        .map(|entry| entry.view.read(cx).shell_meta())
        .unwrap_or_default();
    let host_data_allowed = workspace
        .host_behind_pane(pane, cx)
        .is_none_or(|host| call.hosts.allows(&host));
    let tab_id = workspace
        .tabs
        .read(cx)
        .get(tab)
        .map(|tab| tab_public(tab.shared_id));
    let mut row = Map::new();
    row.insert("id".into(), json!(workspace.public_pane_id(pane)));
    row.insert("space".into(), json!(candidate.space));
    row.insert("tab".into(), json!(tab_id));
    row.insert("label".into(), json!(candidate.label));
    row.insert("focused".into(), json!(candidate.focused));
    row.insert("kind".into(), json!(if ssh { "ssh" } else { "local" }));
    if host_data_allowed {
        row.insert("cwd".into(), json!(cwd));
        row.insert("processTitle".into(), json!(process_title));
    }
    Ok(Value::Object(row))
}

fn pane_capture(
    workspace: &mut Workspace,
    call: &Call,
    cx: &mut Context<Workspace>,
) -> CommandResult {
    let args = serde_json::from_value::<CaptureArgs>(call.args.clone())
        .map_err(|error| CommandError::bad_args(error.to_string()))?;
    let lines = args.lines.unwrap_or(DEFAULT_CAPTURE_LINES);
    if !(1..=MAX_CAPTURE_LINES).contains(&lines) {
        return Err(CommandError::bad_args(
            "capture `lines` must be between 1 and 10000",
        ));
    }
    let pane_id = call
        .target
        .pane
        .as_deref()
        .ok_or_else(|| CommandError::no_target("pane.capture requires a terminal pane"))?;
    let (_, pane) = workspace.pane_with_public_id(pane_id, cx)?;
    let terminal = workspace
        .panes
        .terminal(pane)
        .map(|entry| entry.view.clone())
        .ok_or_else(|| CommandError::unavailable("the pane is not a terminal"))?;
    let mut captured = terminal.update(cx, |terminal, _| terminal.recent_lines(lines as usize));
    if args.trim {
        while captured.first().is_some_and(|line| line.trim().is_empty()) {
            captured.remove(0);
        }
        while captured.last().is_some_and(|line| line.trim().is_empty()) {
            captured.pop();
        }
    }
    let text = captured.join("\n");
    Ok(json!({
        "pane": workspace.public_pane_id(pane),
        "lines": captured,
        "text": text
    }))
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use gpui::TestAppContext;
    use labonair_commands_core::{Actor, CommandErrorCode, CommandTarget};
    use serde_json::json;

    use crate::command_test_support::{
        install, on_pane, open_ssh, open_terminal, public_id, run, start,
    };
    use crate::test_fixture::Fixture;

    use super::*;

    fn tab_rows(result: &Value) -> &[Value] {
        result.as_array().expect("tab list is an array")
    }

    fn set_terminal_metadata(
        fixture: &Fixture,
        cx: &mut gpui::VisualTestContext,
        cwd: &str,
        process_title: &str,
    ) {
        fixture.workspace.update(cx, |workspace, cx| {
            let tab = workspace.tabs.read(cx).active_id();
            workspace.tabs.update(cx, |tabs, cx| {
                tabs.set_custom_title(tab, None, cx);
                tabs.sync_workspace_meta(
                    tab,
                    Some(cwd.to_owned()),
                    Some(process_title.to_owned()),
                    cx,
                );
            });
        });
    }

    fn active_pane_id(fixture: &Fixture, cx: &mut gpui::VisualTestContext) -> String {
        let pane = fixture
            .workspace
            .read_with(cx, |workspace, cx| workspace.active_pane(cx).unwrap().1);
        public_id(fixture, cx, pane)
    }

    #[gpui::test]
    fn space_list_reports_the_active_space(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        let result = run(
            cx,
            command_ids::SPACE_LIST,
            Value::Null,
            Actor::User,
            CommandTarget::default(),
        )
        .unwrap();
        let spaces = result.as_array().unwrap();
        assert!(spaces.iter().any(|space| space["active"] == json!(true)));
        assert!(spaces.iter().all(|space| space.get("tabCount").is_some()));
    }

    #[gpui::test]
    fn tab_list_hides_cwd_and_title_of_blocked_ssh_tabs_for_automation(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &["blocked", "allowed"], &["blocked"]);
        open_ssh(&fixture, cx, "blocked");
        set_terminal_metadata(&fixture, cx, "/blocked", "blocked process");
        fixture.workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_ssh_tab("unknown".into(), window, cx)
        });
        fixture.wait(cx, "both ssh panes", |workspace, _| {
            workspace.panes.ssh_links().count() == 2
        });
        set_terminal_metadata(&fixture, cx, "/unknown", "unknown process");

        let result = run(
            cx,
            command_ids::TAB_LIST,
            Value::Null,
            Actor::Automation,
            CommandTarget::default(),
        )
        .unwrap();
        let rows = tab_rows(&result);
        assert_eq!(rows.len(), 2);
        assert!(rows
            .iter()
            .all(|row| !row.as_object().unwrap().contains_key("cwd")));
        assert!(rows
            .iter()
            .all(|row| !row.as_object().unwrap().contains_key("processTitle")));
        assert!(rows
            .iter()
            .all(|row| row["label"] != json!("blocked process")
                && row["label"] != json!("unknown process")));
    }

    #[gpui::test]
    fn tab_list_shows_everything_to_a_user(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &["blocked"]);
        open_ssh(&fixture, cx, "blocked");
        set_terminal_metadata(&fixture, cx, "/private", "private process");

        let result = run(
            cx,
            command_ids::TAB_LIST,
            Value::Null,
            Actor::User,
            CommandTarget::default(),
        )
        .unwrap();
        let row = &tab_rows(&result)[0];
        assert_eq!(row["cwd"], json!("/private"));
        assert_eq!(row["processTitle"], json!("private process"));
        assert_eq!(row["label"], json!("private process"));
    }

    #[gpui::test]
    fn tab_list_shows_cwd_for_local_tabs_to_automation(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        open_terminal(&fixture, cx);
        set_terminal_metadata(&fixture, cx, "/workspace", "cargo test");

        let result = run(
            cx,
            command_ids::TAB_LIST,
            Value::Null,
            Actor::Automation,
            CommandTarget::default(),
        )
        .unwrap();
        let row = &tab_rows(&result)[0];
        assert_eq!(row["cwd"], json!("/workspace"));
        assert_eq!(row["processTitle"], json!("cargo test"));
    }

    #[gpui::test]
    fn pane_list_marks_ssh_panes(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &["blocked"]);
        open_ssh(&fixture, cx, "blocked");

        let result = run(
            cx,
            command_ids::PANE_LIST,
            Value::Null,
            Actor::Automation,
            CommandTarget::default(),
        )
        .unwrap();
        assert_eq!(result[0]["kind"], json!("ssh"));
        assert!(result[0].get("host").is_none());
        assert!(result[0].get("cwd").is_none());
        assert!(result[0].get("processTitle").is_none());
    }

    #[gpui::test]
    fn pane_capture_on_a_blocked_host_is_denied(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &["blocked"], &["blocked"]);
        open_ssh(&fixture, cx, "blocked");
        let pane = fixture.workspace.read_with(cx, |workspace, cx| {
            let (_, pane) = workspace.active_pane(cx).unwrap();
            pane
        });
        let pane = public_id(&fixture, cx, pane);

        let error = run(
            cx,
            command_ids::PANE_CAPTURE,
            Value::Null,
            Actor::Automation,
            crate::command_test_support::on_pane(&pane),
        )
        .unwrap_err();
        assert_eq!(error.code, CommandErrorCode::Denied);
    }

    #[gpui::test]
    fn pane_get_on_a_blocked_host_is_denied(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &["blocked"], &["blocked"]);
        open_ssh(&fixture, cx, "blocked");
        let pane = active_pane_id(&fixture, cx);
        let error = run(
            cx,
            command_ids::PANE_GET,
            Value::Null,
            Actor::Automation,
            on_pane(&pane),
        )
        .unwrap_err();
        assert_eq!(error.code, CommandErrorCode::Denied);
    }

    #[gpui::test]
    fn pane_get_with_a_free_host_returns_metadata(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &["free"], &[]);
        open_ssh(&fixture, cx, "free");
        let pane = active_pane_id(&fixture, cx);
        let result = run(
            cx,
            command_ids::PANE_GET,
            Value::Null,
            Actor::Automation,
            on_pane(&pane),
        )
        .unwrap();
        assert_eq!(result["kind"], json!("ssh"));
        assert!(result.get("cwd").is_some());
        assert!(result.get("processTitle").is_some());
    }

    #[gpui::test]
    fn pane_get_on_a_local_pane_returns_metadata(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        open_terminal(&fixture, cx);
        set_terminal_metadata(&fixture, cx, "/workspace", "cargo test");
        let pane = active_pane_id(&fixture, cx);
        let result = run(
            cx,
            command_ids::PANE_GET,
            Value::Null,
            Actor::Automation,
            on_pane(&pane),
        )
        .unwrap();
        assert_eq!(result["kind"], json!("local"));
        assert!(result["cwd"].as_str().is_some());
        assert!(result.get("processTitle").is_some());
    }

    #[gpui::test]
    fn pane_capture_on_a_free_host_succeeds(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &["free"], &[]);
        open_ssh(&fixture, cx, "free");
        let pane = active_pane_id(&fixture, cx);
        let result = run(
            cx,
            command_ids::PANE_CAPTURE,
            json!({"lines": 10}),
            Actor::Automation,
            on_pane(&pane),
        )
        .unwrap();
        assert_eq!(result["pane"], json!(pane));
        assert!(result["lines"].is_array());
        assert!(result["text"].is_string());
    }

    #[gpui::test]
    fn pane_capture_on_a_local_pane_succeeds(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        open_terminal(&fixture, cx);
        let pane = active_pane_id(&fixture, cx);
        let result = run(
            cx,
            command_ids::PANE_CAPTURE,
            Value::Null,
            Actor::Automation,
            on_pane(&pane),
        )
        .unwrap();
        assert_eq!(result["pane"], json!(pane));
        assert!(result["lines"].is_array());
        assert!(result["text"].is_string());
    }

    #[gpui::test]
    fn pane_capture_with_more_than_10000_lines_is_bad_args(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        open_terminal(&fixture, cx);
        let pane = active_pane_id(&fixture, cx);
        let error = run(
            cx,
            command_ids::PANE_CAPTURE,
            json!({"lines": 10_001}),
            Actor::Automation,
            on_pane(&pane),
        )
        .unwrap_err();
        assert_eq!(error.code, CommandErrorCode::BadArgs);
    }

    #[gpui::test]
    fn pane_get_without_a_target_is_no_target(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        let error = run(
            cx,
            command_ids::PANE_GET,
            Value::Null,
            Actor::Automation,
            CommandTarget::default(),
        )
        .unwrap_err();
        assert_eq!(error.code, CommandErrorCode::NoTarget);
    }

    #[gpui::test]
    fn pane_list_with_200_panes_answers_within_one_second(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        fixture.workspace.update(cx, |workspace, cx| {
            workspace.tabs.update(cx, |tabs, cx| {
                for _ in 0..200 {
                    tabs.open_in_background(
                        crate::pane_kind::PaneKind::Terminal,
                        crate::tabs::TabData::default(),
                        cx,
                    );
                }
            });
        });

        let started = Instant::now();
        let answer = start(
            cx,
            command_ids::PANE_LIST,
            Value::Null,
            Actor::User,
            CommandTarget::default(),
        );
        for _ in 0..20 {
            cx.run_until_parked();
            if answer.borrow().is_some() {
                break;
            }
        }
        let elapsed = started.elapsed();
        assert!(
            elapsed < Duration::from_millis(50),
            "query took {elapsed:?}"
        );
        let result = answer
            .borrow_mut()
            .take()
            .expect("query completed")
            .unwrap();
        assert_eq!(result.as_array().unwrap().len(), 200);
    }
}
