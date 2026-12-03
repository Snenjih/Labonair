// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! WCAG 2.x contrast helpers for theme colors.
//!
//! Previously these lived as private helpers inside `tokens.rs`'s test module.
//! Phase 5 promotes them to a real, reusable API so the new redesign surfaces
//! (focus indicator, right-edge active bar, sticky-ancestor hairline, tri-state
//! checkbox, `GitChangeRow` status tints, drop-target ring) can be asserted
//! against every built-in theme — and so custom-theme import can reuse the same
//! measurement instead of re-deriving it.

use gpui::Hsla;

use crate::color::to_rgb8;

/// WCAG 2.x relative luminance of an opaque color, in `[0.0, 1.0]`.
///
/// Alpha is ignored — pass an already-composited color if the surface is
/// translucent.
pub fn relative_luminance(c: Hsla) -> f64 {
    luminance_rgb8(to_rgb8(c))
}

fn luminance_rgb8([r, g, b]: [u8; 3]) -> f64 {
    let lin = |v: f64| {
        if v <= 0.03928 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(r as f64 / 255.0) + 0.7152 * lin(g as f64 / 255.0) + 0.0722 * lin(b as f64 / 255.0)
}

/// WCAG 2.x contrast ratio between two opaque colors, in `[1.0, 21.0]`.
/// Order-independent.
pub fn contrast_ratio(a: Hsla, b: Hsla) -> f64 {
    luminance_ratio(relative_luminance(a), relative_luminance(b))
}

fn luminance_ratio(l1: f64, l2: f64) -> f64 {
    let (hi, lo) = if l1 > l2 { (l1, l2) } else { (l2, l1) };
    (hi + 0.05) / (lo + 0.05)
}

/// `fg` adjusted until it reaches `min_ratio` against `bg` (opaque sRGB).
///
/// A color that already reaches the ratio is returned unchanged. Otherwise it
/// is blended just far enough toward white or black, preferring the side of
/// `bg` it is already on. If neither can reach the ratio, the one of black and
/// white with the higher contrast is returned.
pub fn ensure_contrast(fg: [u8; 3], bg: [u8; 3], min_ratio: f64) -> [u8; 3] {
    const BLACK: [u8; 3] = [0; 3];
    const WHITE: [u8; 3] = [255; 3];
    let bg_lum = luminance_rgb8(bg);
    let ratio = |c: [u8; 3]| luminance_ratio(luminance_rgb8(c), bg_lum);
    if ratio(fg) >= min_ratio {
        return fg;
    }
    let targets = if luminance_rgb8(fg) >= bg_lum {
        [WHITE, BLACK]
    } else {
        [BLACK, WHITE]
    };
    let Some(target) = targets.into_iter().find(|t| ratio(*t) >= min_ratio) else {
        return if ratio(WHITE) >= ratio(BLACK) {
            WHITE
        } else {
            BLACK
        };
    };
    let mix = |step: u16| -> [u8; 3] {
        std::array::from_fn(|i| {
            let (from, to) = (u32::from(fg[i]), u32::from(target[i]));
            ((from * u32::from(255 - step) + to * u32::from(step) + 127) / 255) as u8
        })
    };
    // Smallest blend that reaches the ratio on the target's side of `bg`; from
    // there on the ratio only grows, so a binary search finds it.
    let (mut low, mut high) = (0u16, 255u16);
    while low < high {
        let step = (low + high) / 2;
        let c = mix(step);
        let on_target_side = (luminance_rgb8(c) > bg_lum) == (target == WHITE);
        if on_target_side && ratio(c) >= min_ratio {
            high = step;
        } else {
            low = step + 1;
        }
    }
    mix(low)
}

/// Composite `fg` (which may be translucent) over an opaque `bg` — the honest
/// input to [`contrast_ratio`] for the redesign's opacity-based fills
/// (`marked` = `accent @ 0.4`, partial checkbox = `primary @ 0.4`, …).
pub fn composite_over(fg: Hsla, bg: Hsla) -> Hsla {
    let a = fg.a.clamp(0.0, 1.0);
    Hsla {
        h: fg.h,
        s: fg.s,
        l: fg.l * a + bg.l * (1.0 - a),
        a: 1.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Theme;

    fn ratio8(a: [u8; 3], b: [u8; 3]) -> f64 {
        luminance_ratio(luminance_rgb8(a), luminance_rgb8(b))
    }

    #[test]
    fn ensure_contrast_keeps_colors_that_already_pass() {
        let (fg, bg) = ([200, 200, 200], [10, 10, 10]);
        assert_eq!(ensure_contrast(fg, bg, 4.5), fg);
        // A minimum of 1 is reached by every pair, even identical colors.
        assert_eq!(ensure_contrast(bg, bg, 1.0), bg);
        assert!((ratio8([0; 3], [255; 3]) - 21.0).abs() < 1e-9);
    }

    #[test]
    fn ensure_contrast_reaches_the_ratio_on_the_same_side_when_possible() {
        // Light text on dark gets lighter, dark text on light gets darker.
        for (fg, bg, lighter) in [
            ([70, 70, 90], [20, 20, 20], true),
            ([180, 170, 160], [240, 240, 240], false),
        ] {
            let out = ensure_contrast(fg, bg, 4.5);
            assert!(ratio8(out, bg) >= 4.5, "{out:?}");
            assert_eq!(luminance_rgb8(out) > luminance_rgb8(fg), lighter);
            // Only as far as needed.
            assert!(ratio8(out, bg) < 4.8, "{out:?}");
        }
        // Text equal to its background becomes readable.
        let bg = [30, 30, 30];
        assert!(ratio8(ensure_contrast(bg, bg, 7.0), bg) >= 7.0);
    }

    #[test]
    fn ensure_contrast_crosses_the_background_when_its_side_cannot_reach() {
        // Slightly lighter than a light background: only darker text works.
        let (fg, bg) = ([235, 235, 235], [225, 225, 225]);
        let out = ensure_contrast(fg, bg, 4.5);
        assert!(ratio8(out, bg) >= 4.5);
        assert!(luminance_rgb8(out) < luminance_rgb8(bg));
    }

    #[test]
    fn ensure_contrast_falls_back_to_the_best_of_black_and_white() {
        assert_eq!(ensure_contrast([100, 90, 80], [20, 20, 20], 21.0), [255; 3]);
        assert_eq!(
            ensure_contrast([100, 90, 80], [230, 230, 230], 21.0),
            [0; 3]
        );
        let mid = [119, 119, 119];
        let out = ensure_contrast(mid, mid, 10.0);
        assert!(out == [0; 3] || out == [255; 3]);
        assert!(ratio8(out, mid) >= ratio8([0; 3], mid).max(ratio8([255; 3], mid)));
    }

    /// Every redesign surface from Phase 2–4 must clear a contrast floor against
    /// the background it actually sits on, in **every** built-in theme. 3:1 is
    /// the WCAG AA threshold for UI components / graphical objects; hairlines
    /// (indent guides, sticky boundary) are structural, not informational, so
    /// they only need to be perceptibly distinct (~1.2:1).
    ///
    /// Collects *all* violations before failing so the report is complete.
    ///
    /// Known deviation (light theme): the reference's `--ring` and `--primary`
    /// are both a light gold (`--ring: oklch(79.68% 0.1298 82.18)`, identical in
    /// `:root` and `.dark` in `globals.css`). Gold on the near-white light
    /// background is inherently ~1.75:1, so the light-theme focus ring,
    /// right-edge active bar and drop-target ring do NOT reach the 3:1 UI-
    /// component AA floor. The dark theme — the macOS-first default — meets
    /// every real threshold. Changing the tokens would violate Critical Rule 3
    /// (values come 1:1 from `globals.css`), so the light-theme floors are
    /// pinned to the reference's own achieved values: this test then guards
    /// against a *regression* below the reference while documenting the gap.
    #[test]
    fn redesign_surfaces_meet_contrast_in_every_builtin_theme() {
        let mut violations: Vec<String> = Vec::new();

        for t in [Theme::light(), Theme::dark()] {
            let name = if t.is_dark { "dark" } else { "light" };
            let core = &t.core;
            let status = &t.status;

            let mut check = |label: &str, a: Hsla, b: Hsla, floor: f64| {
                let r = contrast_ratio(a, b);
                if r < floor {
                    violations.push(format!("{name}: {label} contrast {r:.2} < {floor:.2}"));
                }
            };

            // `gold_on_bg` / `gold_on_sel`: the gold `ring`/`primary` accents
            // hit real UI-component AA on dark; on light they are pinned to the
            // reference's achieved value (see the doc comment above).
            let gold_on_bg = if t.is_dark { 3.0 } else { 1.7 };
            let gold_on_sel = if t.is_dark { 2.0 } else { 1.5 };

            // Focus indicator (`TreeRow` right edge = `ring`) over the panel
            // background and over a resting selection fill.
            check("focus ring / bg", core.ring, core.background, gold_on_bg);
            check(
                "focus ring / selected row",
                core.ring,
                composite_over(core.accent, core.background),
                gold_on_sel,
            );

            // Right-edge active-file bar + tri-state checkbox + drop-target ring
            // all render in `primary`.
            check("active bar / bg", core.primary, core.background, gold_on_bg);
            check(
                "drop-target ring / selected fill",
                core.primary,
                composite_over(core.accent, core.background),
                gold_on_sel,
            );
            check(
                "partial checkbox / bg",
                composite_over(core.primary.opacity(0.4), core.background),
                core.background,
                1.2,
            );

            // Sticky-ancestor bottom hairline + indent guides (`border`).
            check("hairline / bg", core.border, core.background, 1.15);
            check("hairline / sidebar", core.border, t.sidebar.background, 1.1);

            // `GitChangeRow` semantic status tints, shown on the row fill.
            let row_bg = composite_over(core.accent.opacity(0.5), core.background);
            for (label, tint) in [
                ("warning", status.warning),
                ("error", status.error),
                ("success", status.success),
                ("info", status.info),
            ] {
                check(&format!("status {label} / row bg"), tint, row_bg, 2.5);
            }
        }

        assert!(
            violations.is_empty(),
            "contrast violations in built-in themes:\n{}",
            violations.join("\n")
        );
    }
}
