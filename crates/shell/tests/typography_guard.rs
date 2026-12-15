// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! CI guard for the unified typography pipeline (ADR 0010).
//!
//! Text in feature crates must follow the UI font size and the Editor font
//! setting, so these constructs are banned outside `labonair-ui-kit` (which
//! owns the primitives and their own scale) and the theme crates:
//!
//! * `.text_size(px(<number>))` — use `labonair_ui_kit::ui_text(cx, px_at_13)`
//!   or `Palette::text`; a literal ignores the `appFontSize` setting.
//! * `.text_xs()` / `.text_sm()` / `.text_base()` / `.text_lg()` / `.text_xl()`
//!   — rem-based, fixed at 16 px per rem, so they ignore the setting too.
//! * `font_family("monospace")` / `font_family("mono")` — not a family GPUI
//!   knows; it silently substitutes an unrelated bundled font. Use
//!   `labonair_ui_kit::code_font(cx)`.
//!
//! Line comments and `#[cfg(test)]` items are
//! excluded. A deliberate exception goes in [`ALLOWED`] with the reason.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "integration test: a panic is the failure signal"
)]

mod common;

use std::fs;
use std::path::Path;

/// Crates that own the typography primitives.
const EXEMPT_CRATES: &[&str] = &["ui-kit", "theme", "theme-tokens"];

/// `(path suffix, reason)` — files that may keep a banned construct.
const ALLOWED: &[(&str, &str)] = &[];

const REM_UTILITIES: &[&str] = &[
    ".text_xs()",
    ".text_sm()",
    ".text_base()",
    ".text_lg()",
    ".text_xl()",
];

#[test]
fn typography_goes_through_the_central_helpers() {
    let mut offenders = Vec::new();
    for path in common::sources(EXEMPT_CRATES) {
        scan_file(&path, &mut offenders);
    }
    assert!(
        offenders.is_empty(),
        "typography bypasses found (use ui_text / Palette::text / code_font, see ADR 0010):\n{}",
        offenders.join("\n")
    );
}

fn is_allowed(path: &Path) -> bool {
    let path = path.to_string_lossy();
    ALLOWED.iter().any(|(suffix, _)| path.ends_with(suffix))
}

/// A literal size: `.text_size(px(` followed by a digit.
fn has_literal_text_size(line: &str) -> bool {
    const NEEDLE: &str = ".text_size(px(";
    line.match_indices(NEEDLE).any(|(at, _)| {
        line[at + NEEDLE.len()..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_digit())
    })
}

fn scan_file(path: &Path, out: &mut Vec<String>) {
    if is_allowed(path) {
        return;
    }
    let text = fs::read_to_string(path).unwrap();
    for (n, line) in common::production_lines(&text) {
        let trimmed = line.trim_start();
        let banned = has_literal_text_size(line)
            || REM_UTILITIES.iter().any(|u| line.contains(u))
            || line.contains("font_family(\"mono");
        if banned {
            out.push(format!("{}:{}: {}", path.display(), n, trimmed));
        }
    }
}
