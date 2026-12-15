// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

use std::path::PathBuf;

use labonair_commands_core::{ArgKind, ArgSpec, CommandDescriptor, CommandError};
use serde_json::Value;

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

pub(crate) fn absolute_path(value: &str) -> Result<PathBuf, CommandError> {
    let path = PathBuf::from(value);
    if path.is_absolute() {
        Ok(path)
    } else {
        Err(CommandError::bad_args(format!(
            "`{value}` is not an absolute path"
        )))
    }
}

fn text(args: &Value, name: &str) -> Option<String> {
    args.get(name).and_then(Value::as_str).map(str::to_string)
}

pub(crate) fn fraction(args: &Value, name: &str, max: f64) -> Result<Option<f32>, CommandError> {
    match args.get(name).and_then(Value::as_f64) {
        None => Ok(None),
        Some(value) if value > 0.0 && value <= max => Ok(Some(value as f32)),
        Some(_) => Err(CommandError::bad_args(format!(
            "argument `{name}` must be above 0 and at most {max}"
        ))),
    }
}

/// A trimmed pane label; empty means "no label".
pub(crate) fn pane_label(value: &str) -> Result<Option<String>, CommandError> {
    let value = value.trim();
    if value.starts_with("pane:") {
        return Err(CommandError::bad_args("a label cannot start with `pane:`"));
    }
    Ok((!value.is_empty()).then(|| value.to_string()))
}

pub(crate) fn launch(args: &Value) -> Result<PaneLaunch, CommandError> {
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
            .map(|cwd| absolute_path(&cwd).map(|p| p.to_string_lossy().into_owned()))
            .transpose()?,
        program,
        label: match text(args, "label") {
            Some(label) => pane_label(&label)?,
            None => None,
        },
        focus: args.get("focus").and_then(Value::as_bool),
    })
}

/// The arguments of the commands that create a terminal pane.
pub(crate) fn with_launch_args(descriptor: CommandDescriptor) -> CommandDescriptor {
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command_ids;
    use labonair_commands_core::CommandErrorCode;
    use serde_json::json;

    #[test]
    fn arguments_become_typed_requests() {
        assert_eq!(
            launch(&json!({"argv": ["top", "-d", "1"], "label": " mon "})),
            Ok(PaneLaunch {
                program: Some(Program::Argv(vec!["top".into(), "-d".into(), "1".into()])),
                label: Some("mon".into()),
                ..PaneLaunch::default()
            })
        );
        for bad in [
            json!({"cwd": "relative"}),
            json!({"argv": ["A=1"]}),
            json!({"argv": ["-i"]}),
        ] {
            let error = launch(&bad).expect_err(&bad.to_string());
            assert_eq!(error.code, CommandErrorCode::BadArgs, "{bad}");
        }
    }

    #[test]
    fn palette_never_offers_a_command_that_needs_arguments() {
        for d in crate::pane_commands::command_descriptors() {
            if [
                command_ids::PANE_SEND_TEXT,
                command_ids::PANE_SEND_KEY,
                command_ids::PANE_SET_LABEL,
            ]
            .contains(&d.id)
            {
                assert!(!d.appears_in_palette(), "{}", d.id);
            }
        }
        for d in crate::surface_commands::command_descriptors() {
            if d.appears_in_palette() {
                assert!(d.args.iter().all(|arg| arg.optional), "{}", d.id);
            }
        }
    }
}
