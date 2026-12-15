// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! CI guard against pictograph icons.
//!
//! Icons are SVGs, never emoji or geometric glyphs.
//!
//! Line comments (`//` / `//!`) and `#[cfg(test)]` items
//! are excluded — decorative glyphs there (`→`, `·`, `▲`, status dots)
//! are explicitly allowed by the audit.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "integration test: a panic is the failure signal"
)]

mod common;

use std::fs;

/// Characters that must never appear as a rendered icon.
///
/// Emoji are matched by range; the rest is the explicit list from the audit's
/// "geometric/technical glyphs used as icons" table. Deliberately *excluded*:
/// arrows (`→ ↔ ↑ ↓`), the middle dot `·`, ellipsis `…`, em dash `—`,
/// disclosure carets `▸ ▾`, status dots `○ ◐ ● ◌`, check/cross marks used in
/// log strings — all sanctioned by the audit as decorative.
const FORBIDDEN: &[char] = &[
    '\u{2699}', // ⚙ gear
    '\u{2702}', // ✂ scissors
    '\u{2728}', // ✨ sparkles
    '\u{270E}', // ✎ pencil
    '\u{270F}', // ✏ pencil
    '\u{26D3}', // ⛓ chains
    '\u{26A0}', // ⚠ warning
    '\u{2611}', // ☑ checked box
    '\u{2610}', // ☐ empty box
    '\u{2302}', // ⌂ house
    '\u{25C8}', // ◈
    '\u{2726}', // ✦
    '\u{21C5}', // ⇅
    '\u{2387}', // ⎇
    '\u{29C9}', // ⧉
    '\u{21BB}', // ↻ refresh
    '\u{2933}', // ⤳
    '\u{FF0B}', // ＋ fullwidth plus
];

fn is_emoji(c: char) -> bool {
    matches!(c as u32, 0x1F000..=0x1FAFF)
}

#[test]
fn no_pictograph_icons_in_sources() {
    let mut offenders = Vec::new();
    for path in common::sources(&[]) {
        let text = fs::read_to_string(&path).unwrap();
        for (n, line) in common::production_lines(&text) {
            for c in line.chars() {
                if is_emoji(c) || FORBIDDEN.contains(&c) {
                    offenders.push(format!("{}:{n}: U+{:04X} {c}", path.display(), c as u32));
                }
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "pseudo-icon glyphs found in crate sources (use `labonair_ui_kit::IconName`):\n{}",
        offenders.join("\n")
    );
}
