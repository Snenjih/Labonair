// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Settings fields of the terminal area.

use super::*;

pub(super) fn fields() -> Vec<AnyField> {
    use FieldControl::{Float, Int, Select, Slider, Switch, Text};
    vec![
        field!(
            terminal.terminal_shell,
            "terminalShell",
            Text,
            "Shell",
            "Program to launch (empty = system default)."
        ),
        field_with_details!(
            terminal.terminal_scrollback,
            "terminalScrollback",
            Int { min: 1000, max: 200_000, step: 1000 },
            "Scrollback lines",
            "Lines of history kept per terminal.",
            "lines",
            "Higher values use more memory."
        ),
        field_with_details!(
            terminal.scrollback_max_size_mb,
            "scrollbackMaxSizeMb",
            Int { min: 1, max: 100, step: 1 },
            "Persisted scrollback size cap",
            "Per-file ceiling for a saved scrollback.",
            "MB",
            "Only applies to persisted scrollback files."
        ),
        field_with_details!(
            terminal.scrollback_retention_days,
            "scrollbackRetentionDays",
            Int { min: 0, max: 365, step: 1 },
            "Persisted scrollback retention",
            "Days a saved scrollback file is kept before cleanup removes it (0 = keep with the session).",
            "days",
            "Cleanup runs when the application starts."
        ),
        field!(
            terminal.terminal_cursor_style,
            "terminalCursorStyle",
            Select(&[
                ("block", "Block"),
                ("underline", "Underline"),
                ("bar", "Bar")
            ]),
            "Cursor style",
            "Shape of the terminal cursor."
        ),
        field!(
            terminal.terminal_cursor_force_style,
            "terminalCursorForceStyle",
            Switch,
            "Force cursor style",
            "Ignore programs that change the cursor shape or blinking, so the cursor style and blink above always apply."
        ),
        field!(
            terminal.terminal_cursor_blink,
            "terminalCursorBlink",
            Switch,
            "Cursor blink",
            "Blink the terminal cursor while the terminal is focused."
        ),
        field_with_details!(
            terminal.terminal_cursor_blink_interval,
            "terminalCursorBlinkInterval",
            Int { min: 100, max: 5000, step: 100 },
            "Cursor blink interval",
            "Time between cursor blink phases.",
            "ms",
            "Only applies while the terminal is focused."
        ),
        field!(
            terminal.terminal_copy_on_select,
            "terminalCopyOnSelect",
            Switch,
            "Copy on select",
            "Copy selected text to the clipboard automatically."
        ),
        field!(
            terminal.terminal_right_click_pastes,
            "terminalRightClickPastes",
            Switch,
            "Right-click pastes",
            "Paste the clipboard on right-click instead of a context menu."
        ),
        field!(
            terminal.terminal_option_as_meta,
            "terminalOptionAsMeta",
            Switch,
            "Option as Meta",
            "macOS: Option+key sends Escape + the key (Option+B = Esc b) instead of the composed character."
        ),
        field!(
            terminal.terminal_word_separator,
            "terminalWordSeparator",
            Text,
            "Word separators",
            "Characters that end a double-click word selection."
        ),
        field!(
            terminal.terminal_scroll_sensitivity,
            "terminalScrollSensitivity",
            Int { min: 1, max: 10, step: 1 },
            "Scroll sensitivity",
            "Multiplier applied to every mouse-wheel scroll step."
        ),
        field!(
            terminal.terminal_fast_scroll_modifier,
            "terminalFastScrollModifier",
            Select(&[
                ("none", "None"),
                ("alt", "Alt"),
                ("ctrl", "Ctrl"),
                ("shift", "Shift")
            ]),
            "Fast-scroll modifier",
            "Held while scrolling, multiplies the scroll step by five."
        ),
        field!(
            terminal.terminal_bell,
            "terminalBell",
            Switch,
            "Audible bell",
            "Play a sound on the terminal bell (macOS only)."
        ),
        field!(
            terminal.confirm_close_terminal_tab,
            "confirmCloseTerminalTab",
            Switch,
            "Confirm close with running shell",
            "Ask before closing a terminal tab whose shell is still running."
        ),
        field_with_details!(
            terminal.terminal_opacity,
            "terminalOpacity",
            Slider { min: 20.0, max: 100.0, intervals: 16, int: true, ticks: false },
            "Background opacity",
            "Terminal background opacity (100 = opaque).",
            "%",
            "Applies to terminal background surfaces."
        ),
        field_with_details!(
            terminal.terminal_minimum_contrast,
            "terminalMinimumContrast",
            Float { min_centi: 100, max_centi: 2100, step_centi: 50 },
            "Minimum contrast",
            "Lighten or darken terminal text that does not reach this contrast ratio against its background.",
            ":1",
            "1.0 is off; 4.5 is the WCAG AA level for text."
        ),
        field!(
            terminal.terminal_environment_variables,
            "terminalEnvironmentVariables",
            Text,
            "Environment variables",
            "Extra env vars for every new shell, as KEY=value,KEY2=value2."
        ),
        field!(
            terminal.terminal_shell_args,
            "terminalShellArgs",
            Text,
            "Shell arguments",
            "Extra arguments appended to the shell, space-separated."
        ),
        field_with_details!(
            terminal.detached_scrollback_lines,
            "detachedScrollbackLines",
            Int { min: 0, max: 200_000, step: 1000 },
            "Background host scrollback",
            "Rows of history the background session host keeps per session.",
            "lines",
            "Only applies to sessions running in the background host."
        ),
    ]
}
