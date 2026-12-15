// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Module-owned keymap runtime: default/user layer composition, context-aware
//! resolution, conflict detection, and the lossless keymap-file editor model.
//! See [`adapter`], [`file`], [`modes`], [`runtime`], and [`management`].
//!
//! This root keeps only two pure keystroke-string helpers shared across the
//! runtime and the keymap UI. Command identity is `CommandId`
//! and default bindings are owner `CommandDescriptor` metadata.

pub mod adapter;
pub mod command_provider;
pub mod file;
pub mod management;
pub mod modes;
pub mod runtime;

pub use labonair_commands_core::keystroke_tokens;

/// Canonicalise a keystroke string so equivalent bindings compare equal
/// regardless of modifier order (`"shift-cmd-d"` == `"cmd-shift-d"`).
/// Chords are canonicalised one keystroke at a time and retain their order.
pub fn normalize_keystrokes(binding: &str) -> String {
    binding
        .split_whitespace()
        .map(normalize_single_keystroke)
        .collect::<Vec<_>>()
        .join(" ")
}

fn normalize_single_keystroke(binding: &str) -> String {
    let mut parts: Vec<&str> = binding.split('-').filter(|s| !s.is_empty()).collect();
    // Trailing "" from a literal "cmd--" (minus key) — restore it.
    let key = if binding.ends_with("--") {
        parts.pop();
        "-"
    } else {
        parts.pop().unwrap_or("")
    };
    let rank = |m: &str| match m {
        "ctrl" | "control" => 0,
        "alt" | "option" => 1,
        "shift" => 2,
        "cmd" | "super" | "platform" | "win" => 3,
        _ => 4,
    };
    parts.sort_by_key(|m| rank(m));
    parts.dedup();
    let mods = parts.join("-");
    if mods.is_empty() {
        key.to_string()
    } else {
        format!("{mods}-{key}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_orders_modifiers_regardless_of_input_order() {
        assert_eq!(normalize_keystrokes("shift-cmd-d"), "shift-cmd-d");
        assert_eq!(normalize_keystrokes("cmd-shift-d"), "shift-cmd-d");
        assert_eq!(normalize_keystrokes("cmd-k cmd-s"), "cmd-k cmd-s");
    }
}
