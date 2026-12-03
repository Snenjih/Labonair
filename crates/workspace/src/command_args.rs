// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Typed requests of the Workspace commands that take arguments or an explicit
//! target (ADR 0034): argument parsing, handler registration and public-id
//! target resolution. Everything here runs without a live workspace; the
//! execution lives in `command_exec`.

use std::path::PathBuf;
use std::rc::Rc;

use gpui::{App, Window};
use labonair_command_palette_core::{
    ArgKind, ArgSpec, CommandDescriptor, CommandError, CommandId, CommandInvocation, CommandResult,
    CommandTarget,
};
use labonair_command_palette_runtime::CommandHandlerRegistry;
use serde_json::Value;

use crate::command_ids;
use crate::pane::{PaneId, SplitDirection};

/// Divider step of `pane::Resize*` without `amount`.
pub(crate) const RESIZE_STEP: f32 = 0.05;

/// What runs in a newly created terminal pane.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Program {
    /// Executed directly; no shell source is built.
    Argv(Vec<String>),
    /// Typed verbatim into the pane's shell.
    Input(String),
}

/// Arguments shared by the commands that create a terminal pane.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct PaneLaunch {
    pub cwd: Option<String>,
    pub program: Option<Program>,
    pub label: Option<String>,
    pub focus: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TabSelector {
    /// 1-based, counting like `tab::Select1`..`tab::Select9`.
    Index(usize),
    /// `tab:<uuid>`.
    Id(String),
}

/// One validated Workspace command.
#[derive(Clone, Debug, PartialEq)]
pub enum WorkspaceRequest {
    NewTerminal(PaneLaunch),
    Split {
        direction: SplitDirection,
        launch: PaneLaunch,
        /// Share of the new pane in the space it splits.
        ratio: Option<f32>,
    },
    Resize {
        direction: SplitDirection,
        amount: Option<f32>,
    },
    SendText(String),
    SendKey(String),
    SetLabel(Option<String>),
    SelectTab(TabSelector),
    /// `None` starts the inline rename; an empty label restores the default.
    RenameTab(Option<String>),
    OpenProject(Option<PathBuf>),
    OpenFile(PathBuf),
}

fn text(args: &Value, name: &str) -> Option<String> {
    args.get(name).and_then(Value::as_str).map(str::to_string)
}

fn fraction(args: &Value, name: &str, max: f64) -> Result<Option<f32>, CommandError> {
    match args.get(name).and_then(Value::as_f64) {
        None => Ok(None),
        Some(value) if value > 0.0 && value <= max => Ok(Some(value as f32)),
        Some(_) => Err(CommandError::bad_args(format!(
            "argument `{name}` must be above 0 and at most {max}"
        ))),
    }
}

fn absolute_path(value: String) -> Result<PathBuf, CommandError> {
    let path = PathBuf::from(&value);
    if path.is_absolute() {
        Ok(path)
    } else {
        Err(CommandError::bad_args(format!(
            "`{value}` is not an absolute path"
        )))
    }
}

/// A trimmed pane label; empty means "no label".
fn pane_label(value: &str) -> Result<Option<String>, CommandError> {
    let value = value.trim();
    if value.starts_with("pane:") {
        return Err(CommandError::bad_args("a label cannot start with `pane:`"));
    }
    Ok((!value.is_empty()).then(|| value.to_string()))
}

fn launch(args: &Value) -> Result<PaneLaunch, CommandError> {
    let program = match (
        args.get("argv").and_then(Value::as_array),
        text(args, "input"),
    ) {
        (Some(argv), _) => {
            let argv: Vec<String> = argv
                .iter()
                .filter_map(|item| item.as_str().map(str::to_string))
                .collect();
            // `argv` runs through `env`, which would read these as its own.
            if argv
                .first()
                .is_none_or(|p| p.is_empty() || p.starts_with('-') || p.contains('='))
            {
                return Err(CommandError::bad_args("`argv[0]` must name a program"));
            }
            Some(Program::Argv(argv))
        }
        (None, input) => input.map(Program::Input),
    };
    Ok(PaneLaunch {
        cwd: text(args, "cwd")
            .map(|cwd| absolute_path(cwd).map(|p| p.to_string_lossy().into_owned()))
            .transpose()?,
        program,
        label: match text(args, "label") {
            Some(label) => pane_label(&label)?,
            None => None,
        },
        focus: args.get("focus").and_then(Value::as_bool),
    })
}

fn split_direction(id: CommandId) -> Option<SplitDirection> {
    Some(match id {
        CommandId::SplitLeft => SplitDirection::Left,
        CommandId::SplitRight => SplitDirection::Right,
        CommandId::SplitUp => SplitDirection::Up,
        CommandId::SplitDown => SplitDirection::Down,
        _ => return None,
    })
}

fn resize_direction(id: CommandId) -> Option<SplitDirection> {
    Some(match id {
        CommandId::ResizePaneLeft => SplitDirection::Left,
        CommandId::ResizePaneRight => SplitDirection::Right,
        CommandId::ResizePaneUp => SplitDirection::Up,
        CommandId::ResizePaneDown => SplitDirection::Down,
        _ => return None,
    })
}

/// The commands registered by [`register_argument_handlers`].
pub(crate) const ARGUMENT_COMMANDS: &[CommandId] = &[
    CommandId::NewTerminalTab,
    CommandId::SplitLeft,
    CommandId::SplitRight,
    CommandId::SplitUp,
    CommandId::SplitDown,
    CommandId::ResizePaneLeft,
    CommandId::ResizePaneRight,
    CommandId::ResizePaneUp,
    CommandId::ResizePaneDown,
    command_ids::PANE_SEND_TEXT,
    command_ids::PANE_SEND_KEY,
    command_ids::PANE_SET_LABEL,
    command_ids::TAB_SELECT,
    command_ids::TAB_RENAME,
    CommandId::OpenProject,
];

/// Parse schema-validated `args` of one of the workspace argument commands.
pub(crate) fn parse(id: CommandId, args: &Value) -> Result<WorkspaceRequest, CommandError> {
    if let Some(direction) = split_direction(id) {
        return Ok(WorkspaceRequest::Split {
            direction,
            launch: launch(args)?,
            ratio: fraction(args, "ratio", 0.9)?,
        });
    }
    if let Some(direction) = resize_direction(id) {
        return Ok(WorkspaceRequest::Resize {
            direction,
            amount: fraction(args, "amount", 1.0)?,
        });
    }
    let required = |name: &str| {
        text(args, name).ok_or_else(|| CommandError::bad_args(format!("missing argument `{name}`")))
    };
    Ok(match id {
        CommandId::NewTerminalTab => WorkspaceRequest::NewTerminal(launch(args)?),
        command_ids::PANE_SEND_TEXT => WorkspaceRequest::SendText(required("text")?),
        command_ids::PANE_SEND_KEY => WorkspaceRequest::SendKey(required("key")?),
        command_ids::PANE_SET_LABEL => WorkspaceRequest::SetLabel(pane_label(&required("label")?)?),
        command_ids::TAB_SELECT => {
            let index = args.get("index").and_then(Value::as_u64);
            WorkspaceRequest::SelectTab(match (index, text(args, "id")) {
                (Some(index @ 1..), None) => TabSelector::Index(index as usize),
                (None, Some(id)) => TabSelector::Id(id),
                _ => {
                    return Err(CommandError::bad_args(
                        "give exactly one of `index` (from 1) or `id`",
                    ))
                }
            })
        }
        command_ids::TAB_RENAME => {
            WorkspaceRequest::RenameTab(text(args, "label").map(|l| l.trim().to_string()))
        }
        CommandId::OpenProject => {
            WorkspaceRequest::OpenProject(text(args, "path").map(absolute_path).transpose()?)
        }
        CommandId::OpenFile => WorkspaceRequest::OpenFile(absolute_path(required("path")?)?),
        _ => {
            return Err(CommandError::unavailable(format!(
                "`{id}` takes no arguments"
            )))
        }
    })
}

/// Add the argument schema of a workspace command to its descriptor.
pub(crate) fn describe(descriptor: CommandDescriptor) -> CommandDescriptor {
    let id = descriptor.id;
    let launch_args = |descriptor: CommandDescriptor| {
        descriptor
            .with_arg(ArgSpec::optional(
                "cwd",
                ArgKind::String,
                "Absolute working directory (local terminals)",
            ))
            .with_arg(ArgSpec::argv(
                "Program and arguments, executed without a shell (local terminals)",
            ))
            .with_arg(ArgSpec::input(
                "Text typed into the new shell; end with a newline to run it",
            ))
            .with_arg(ArgSpec::optional("label", ArgKind::String, "Pane label"))
            .with_arg(ArgSpec::optional(
                "focus",
                ArgKind::Boolean,
                "Focus the new pane (default: only without a target)",
            ))
    };
    if split_direction(id).is_some() {
        return launch_args(descriptor).with_arg(ArgSpec::optional(
            "ratio",
            ArgKind::Number,
            "Share of the new pane, above 0 and at most 0.9",
        ));
    }
    if resize_direction(id).is_some() {
        return descriptor.with_arg(ArgSpec::optional(
            "amount",
            ArgKind::Number,
            "Fraction of the split, above 0 and at most 1 (default 0.05)",
        ));
    }
    match id {
        CommandId::NewTerminalTab => launch_args(descriptor),
        command_ids::PANE_SEND_TEXT => descriptor.with_arg(ArgSpec::required(
            "text",
            ArgKind::String,
            "Text written verbatim to the terminal",
        )),
        command_ids::PANE_SEND_KEY => descriptor.with_arg(ArgSpec::required(
            "key",
            ArgKind::String,
            "One keystroke, for example `ctrl-c` or `enter`",
        )),
        command_ids::PANE_SET_LABEL => descriptor.with_arg(ArgSpec::required(
            "label",
            ArgKind::String,
            "Pane label; empty removes it",
        )),
        command_ids::TAB_SELECT => descriptor
            .with_arg(ArgSpec::optional(
                "index",
                ArgKind::Integer,
                "Tab position, from 1",
            ))
            .with_arg(ArgSpec::optional("id", ArgKind::String, "`tab:<uuid>`")),
        command_ids::TAB_RENAME => descriptor.with_arg(ArgSpec::optional(
            "label",
            ArgKind::String,
            "New title; empty restores the default, absent edits inline",
        )),
        CommandId::OpenProject => descriptor.with_arg(ArgSpec::optional(
            "path",
            ArgKind::String,
            "Absolute project directory; absent asks",
        )),
        _ => descriptor,
    }
}

/// Executes a parsed request; the Workspace in the app, a recorder in tests.
pub(crate) type RequestExecutor =
    Rc<dyn Fn(WorkspaceRequest, &CommandInvocation, &mut Window, &mut App) -> CommandResult>;

pub(crate) fn register_argument_handlers(
    registry: &mut CommandHandlerRegistry,
    execute: RequestExecutor,
) {
    for &id in ARGUMENT_COMMANDS {
        let execute = execute.clone();
        registry
            .register_typed(id, move |args, call, window, cx| {
                execute(parse(id, &args)?, call, window, cx)
            })
            .expect("workspace argument command handler must have a unique id");
    }
}

// ───────────────────────────── targets ───────────────────────────────

/// One pane as seen by target resolution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PaneCandidate {
    /// `space:<uuid>` of the pane's tab.
    pub space: String,
    /// `tab:<uuid>`.
    pub tab: String,
    pub tab_key: u64,
    pub pane: PaneId,
    /// `pane:<uuid>`, if one was ever handed out or persisted.
    pub id: Option<String>,
    pub label: Option<String>,
    /// The focused pane of its tab.
    pub focused: bool,
}

/// The pane a non-space-only `target` names. An empty target is the focused
/// pane of `active_tab`; a space alone only resolves for the active tab.
pub(crate) fn resolve_pane<'a>(
    panes: &'a [PaneCandidate],
    target: &CommandTarget,
    active_tab: Option<u64>,
) -> Result<&'a PaneCandidate, CommandError> {
    let in_scope = |c: &&PaneCandidate| {
        target.space.as_ref().is_none_or(|s| *s == c.space)
            && target.tab.as_ref().is_none_or(|t| *t == c.tab)
    };
    let scoped: Vec<&PaneCandidate> = panes.iter().filter(in_scope).collect();
    let matches: Vec<&PaneCandidate> = match &target.pane {
        Some(pane) => {
            let exact_id: Vec<_> = scoped
                .iter()
                .copied()
                .filter(|candidate| {
                    candidate
                        .id
                        .as_deref()
                        .is_some_and(|id| id.eq_ignore_ascii_case(pane))
                })
                .collect();
            if !exact_id.is_empty() {
                exact_id
            } else {
                let labels: Vec<_> = scoped
                    .iter()
                    .copied()
                    .filter(|candidate| {
                        candidate
                            .label
                            .as_deref()
                            .is_some_and(|label| label.eq_ignore_ascii_case(pane))
                    })
                    .collect();
                if !labels.is_empty() {
                    labels
                } else if let Ok(position) = pane.parse::<usize>() {
                    if position == 0 {
                        Vec::new()
                    } else {
                        scoped.get(position - 1).copied().into_iter().collect()
                    }
                } else if pane.len() >= 4 {
                    scoped
                        .iter()
                        .copied()
                        .filter(|candidate| {
                            candidate.id.as_deref().is_some_and(|id| {
                                id.rsplit_once(':')
                                    .map_or(id, |(_, suffix)| suffix)
                                    .to_ascii_lowercase()
                                    .ends_with(&pane.to_ascii_lowercase())
                            })
                        })
                        .collect()
                } else {
                    Vec::new()
                }
            }
        }
        None => scoped
            .into_iter()
            .filter(|c| c.focused && (target.tab.is_some() || Some(c.tab_key) == active_tab))
            .collect(),
    };
    match matches.as_slice() {
        [one] => Ok(one),
        [] => Err(CommandError::no_target("no pane matches the target")),
        _ => Err(CommandError::ambiguous_target(format!(
            "target matches several panes: {}",
            matches
                .iter()
                .map(|candidate| candidate
                    .id
                    .as_deref()
                    .or(candidate.label.as_deref())
                    .unwrap_or("unknown"))
                .collect::<Vec<_>>()
                .join(", ")
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command_provider::WorkspaceCommandProvider;
    use labonair_command_palette_core::{CommandErrorCode, CommandOrigin, CommandProvider};
    use serde_json::json;
    use std::cell::RefCell;

    fn descriptor(id: CommandId) -> CommandDescriptor {
        WorkspaceCommandProvider
            .commands()
            .into_iter()
            .find(|d| d.id == id)
            .unwrap_or_else(|| panic!("{id} has no descriptor"))
    }

    #[gpui::test]
    fn every_argument_command_runs_through_the_registry(cx: &mut gpui::TestAppContext) {
        let seen: Rc<RefCell<Vec<WorkspaceRequest>>> = Rc::default();
        let record = seen.clone();
        let mut registry = CommandHandlerRegistry::default();
        register_argument_handlers(
            &mut registry,
            Rc::new(move |request, _, _, _| {
                record.borrow_mut().push(request);
                Ok(Value::Null)
            }),
        );
        let window = cx.add_empty_window();
        window.update(|window, cx| {
            for &id in ARGUMENT_COMMANDS {
                let args = match id {
                    command_ids::PANE_SEND_TEXT => json!({"text": "ls\n"}),
                    command_ids::PANE_SEND_KEY => json!({"key": "ctrl-c"}),
                    command_ids::PANE_SET_LABEL => json!({"label": "build"}),
                    command_ids::TAB_SELECT => json!({"index": 2}),
                    _ => Value::Null,
                };
                registry
                    .prepare(
                        &descriptor(id),
                        &args,
                        CommandInvocation::new(CommandOrigin::Cli),
                    )
                    .unwrap_or_else(|e| panic!("{id}: {e}"))
                    .run(window, cx)
                    .unwrap_or_else(|e| panic!("{id}: {e}"));
            }
        });
        assert_eq!(seen.borrow().len(), ARGUMENT_COMMANDS.len());
    }

    #[test]
    fn arguments_become_typed_requests() {
        assert_eq!(
            parse(
                CommandId::SplitRight,
                &json!({"argv": ["top", "-d", "1"], "label": " mon ", "ratio": 0.3})
            ),
            Ok(WorkspaceRequest::Split {
                direction: SplitDirection::Right,
                launch: PaneLaunch {
                    program: Some(Program::Argv(vec!["top".into(), "-d".into(), "1".into()])),
                    label: Some("mon".into()),
                    ..PaneLaunch::default()
                },
                ratio: Some(0.3),
            })
        );
        for (id, bad) in [
            (CommandId::NewTerminalTab, json!({"cwd": "relative"})),
            (CommandId::NewTerminalTab, json!({"argv": ["A=1"]})),
            (CommandId::NewTerminalTab, json!({"argv": ["-i"]})),
            (CommandId::SplitUp, json!({"ratio": 1.0})),
            (CommandId::ResizePaneUp, json!({"amount": 0})),
            (command_ids::PANE_SET_LABEL, json!({"label": "pane:x"})),
            (command_ids::TAB_SELECT, json!({})),
            (command_ids::TAB_SELECT, json!({"index": 0})),
            (command_ids::TAB_SELECT, json!({"index": 1, "id": "tab:x"})),
        ] {
            let error = parse(id, &bad).expect_err(&bad.to_string());
            assert_eq!(error.code, CommandErrorCode::BadArgs, "{bad}");
        }
    }

    #[test]
    fn palette_never_offers_a_command_that_needs_arguments() {
        for id in [
            command_ids::PANE_SEND_TEXT,
            command_ids::PANE_SEND_KEY,
            command_ids::PANE_SET_LABEL,
            command_ids::TAB_SELECT,
        ] {
            assert!(!descriptor(id).appears_in_palette(), "{id}");
        }
        for d in WorkspaceCommandProvider.commands() {
            if d.appears_in_palette() && ARGUMENT_COMMANDS.contains(&d.id) {
                parse(d.id, &json!({})).unwrap_or_else(|e| panic!("{}: {e}", d.id));
            }
        }
    }

    fn candidate(tab_key: u64, pane: PaneId, label: &str, focused: bool) -> PaneCandidate {
        PaneCandidate {
            space: "space:a".into(),
            tab: format!("tab:{tab_key}"),
            tab_key,
            pane,
            id: Some(format!("pane:{pane}")),
            label: (!label.is_empty()).then(|| label.to_string()),
            focused,
        }
    }

    #[test]
    fn targets_resolve_by_id_label_tab_and_focus() {
        let panes = [
            candidate(1, 10, "build", true),
            candidate(1, 11, "logs", false),
            candidate(2, 20, "logs", true),
        ];
        let target = |tab: Option<&str>, pane: Option<&str>| CommandTarget {
            space: None,
            tab: tab.map(str::to_string),
            pane: pane.map(str::to_string),
        };
        let pane = |t: CommandTarget| resolve_pane(&panes, &t, Some(1)).map(|c| c.pane);
        let code = |t: CommandTarget| pane(t).expect_err("error").code;
        assert_eq!(pane(CommandTarget::default()), Ok(10));
        assert_eq!(pane(target(None, Some("pane:11"))), Ok(11));
        assert_eq!(pane(target(None, Some("build"))), Ok(10));
        assert_eq!(pane(target(None, Some("BUILD"))), Ok(10));
        assert_eq!(pane(target(Some("tab:1"), Some("2"))), Ok(11));
        assert_eq!(pane(target(Some("tab:2"), None)), Ok(20));
        assert_eq!(pane(target(Some("tab:2"), Some("logs"))), Ok(20));
        assert_eq!(
            code(target(None, Some("logs"))),
            CommandErrorCode::AmbiguousTarget
        );
        assert_eq!(
            code(target(None, Some("pane:99"))),
            CommandErrorCode::NoTarget
        );
        assert_eq!(
            code(target(Some("tab:9"), None)),
            CommandErrorCode::NoTarget
        );
    }

    #[test]
    fn target_suffix_requires_four_characters_and_reports_ambiguous_matches() {
        let mut first = candidate(1, 10, "first", true);
        first.id = Some("pane:0000dead".into());
        let mut second = candidate(1, 20, "second", false);
        second.id = Some("pane:1111dead".into());
        let panes = [first, second];
        let target = |pane: &str| CommandTarget {
            space: Some("space:a".into()),
            tab: None,
            pane: Some(pane.into()),
        };
        let short = resolve_pane(&panes, &target("aa"), Some(1))
            .expect_err("suffix shorter than four is not accepted");
        assert_eq!(short.code, CommandErrorCode::NoTarget);
        let unique = resolve_pane(&panes, &target("0000dead"), Some(1))
            .expect("full suffix uniquely identifies first pane");
        assert_eq!(unique.pane, 10);
        let error = resolve_pane(&panes, &target("dead"), Some(1))
            .expect_err("matching suffix is ambiguous");
        assert_eq!(error.code, CommandErrorCode::AmbiguousTarget);
    }
}
