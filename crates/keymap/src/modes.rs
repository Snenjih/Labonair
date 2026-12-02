// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Key modes (ADR 0033): action names, the `EnterMode` argument and labels.
//! UI-free; the running mode stack lives in `labonair-keymap-ui`.

use labonair_command_palette_core::CommandDescriptor;
use serde_json::Value;

use crate::file::{EffectiveBinding, TERMINAL_SEND_KEYSTROKE, TERMINAL_SEND_TEXT};

/// Enters the mode named by the argument.
pub const ENTER_MODE: &str = "keymap::EnterMode";
/// Leaves the most recently entered mode.
pub const EXIT_MODE: &str = "keymap::ExitMode";
/// Leaves every mode.
pub const EXIT_ALL_MODES: &str = "keymap::ExitAllModes";
/// The keymap-owned mode actions; they are not palette commands.
pub const MODE_ACTIONS: [&str; 3] = [ENTER_MODE, EXIT_MODE, EXIT_ALL_MODES];

/// A mode name matches `^[a-z0-9_-]+$`.
pub fn is_valid_mode_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

/// The decoded argument of [`ENTER_MODE`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnterModeArg {
    pub name: String,
    /// Leave the mode as soon as one of its bindings fires.
    pub once: bool,
}

/// Decode `"resize"` or `{"name": "resize", "once": true}` (the latter as the
/// JSON text the file parser stores).
pub fn parse_enter_mode(arg: &str) -> Result<EnterModeArg, String> {
    let (name, once) = if arg.starts_with('{') {
        let Ok(Value::Object(object)) = serde_json::from_str(arg) else {
            return Err("invalid `keymap::EnterMode` argument".to_string());
        };
        if object.keys().any(|key| key != "name" && key != "once") {
            return Err("`keymap::EnterMode` accepts only `name` and `once`".to_string());
        }
        let once = match object.get("once") {
            None => false,
            Some(Value::Bool(once)) => *once,
            Some(_) => return Err("`once` must be a boolean".to_string()),
        };
        let Some(Value::String(name)) = object.get("name") else {
            return Err("`keymap::EnterMode` needs a `name` string".to_string());
        };
        (name.clone(), once)
    } else {
        (arg.to_string(), false)
    };
    if !is_valid_mode_name(&name) {
        return Err(format!("invalid mode name `{name}` (use `a-z0-9_-`)"));
    }
    Ok(EnterModeArg { name, once })
}

/// Human-readable description of what a binding does.
pub fn binding_label<'a>(
    binding: &EffectiveBinding,
    descriptors: impl IntoIterator<Item = &'a CommandDescriptor>,
) -> String {
    match binding.action.as_str() {
        ENTER_MODE => match binding.arg.as_deref().map(parse_enter_mode) {
            Some(Ok(enter)) => format!("Enter {} mode", enter.name),
            _ => "Enter mode".to_string(),
        },
        EXIT_MODE => "Exit mode".to_string(),
        EXIT_ALL_MODES => "Exit all modes".to_string(),
        TERMINAL_SEND_TEXT => "Send text".to_string(),
        TERMINAL_SEND_KEYSTROKE => match &binding.arg {
            Some(keystroke) => format!("Send {keystroke}"),
            None => "Send keystroke".to_string(),
        },
        action => {
            let wanted =
                labonair_command_palette_core::canonical_action_name(action).unwrap_or(action);
            let title = descriptors
                .into_iter()
                .find(|descriptor| descriptor.id.action_name() == wanted)
                .map_or_else(|| action.to_string(), |d| d.title.clone());
            match &binding.params {
                Some(params) => format!("{title} {params}"),
                None => title,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enter_mode_argument_forms() {
        assert_eq!(
            parse_enter_mode("resize").unwrap(),
            EnterModeArg {
                name: "resize".into(),
                once: false
            }
        );
        assert!(
            parse_enter_mode(r#"{"name":"a-1_b","once":true}"#)
                .unwrap()
                .once
        );
        for bad in ["", "Resize", "a b", "{}", r#"{"name":"a","once":1}"#] {
            assert!(parse_enter_mode(bad).is_err(), "{bad}");
        }
    }
}
