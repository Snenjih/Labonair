// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The typography contract (ADR 0017).
//!
//! Three roles — UI chrome, editor, terminal — share one shape: a
//! [`FontInput`] (what the user configured, possibly a CSS-style family
//! stack) is [`resolve`]d against the installed families into a [`FontSpec`]
//! (one concrete family, a glyph-fallback list, and clamped numbers). This is
//! the only place that parses stacks, clamps ranges, or picks fallbacks.
//! GPUI resolves exactly one family name and silently substitutes its own
//! fallback list for an unknown one, so nothing downstream may pass an
//! unresolved string to the text system.

use crate::font_families::{MONO_FONT_FAMILY, UI_FONT_FAMILY};

/// Which part of the product a font is for. Every role has the same settings;
/// only defaults and bounds differ.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum FontRole {
    /// Application chrome (tabs, panels, menus, dialogs, settings).
    Ui,
    /// Code editor buffer and gutter.
    Editor,
    /// Terminal emulator cells.
    Terminal,
}

impl FontRole {
    pub const ALL: [FontRole; 3] = [FontRole::Ui, FontRole::Editor, FontRole::Terminal];

    /// The bundled family this role falls back to when nothing configured is
    /// installed.
    pub fn default_family(self) -> &'static str {
        match self {
            FontRole::Ui => UI_FONT_FAMILY,
            FontRole::Editor | FontRole::Terminal => MONO_FONT_FAMILY,
        }
    }

    /// Glyph-level fallbacks appended after the chosen family (symbols,
    /// scripts the family lacks).
    pub fn glyph_fallbacks(self) -> &'static [&'static str] {
        match self {
            FontRole::Ui => &[".SystemUIFont"],
            FontRole::Editor | FontRole::Terminal => &["SFMono-Regular", "Menlo"],
        }
    }

    /// The defaults a role starts with.
    pub fn defaults(self) -> FontInput {
        let (size, line_height) = match self {
            FontRole::Ui => (13.0, 1.6),
            FontRole::Editor => (13.0, 1.55),
            FontRole::Terminal => (14.0, 1.05),
        };
        FontInput {
            family: self.default_family().to_string(),
            size,
            weight: 400,
            line_height,
            ligatures: true,
            fallbacks: Vec::new(),
        }
    }

    /// The bounds [`resolve`] clamps to.
    pub fn limits(self) -> FontLimits {
        match self {
            FontRole::Ui => FontLimits {
                size: (8.0, 32.0),
                line_height: (1.0, 2.5),
            },
            FontRole::Editor => FontLimits {
                size: (6.0, 72.0),
                line_height: (1.0, 2.5),
            },
            FontRole::Terminal => FontLimits {
                size: (6.0, 72.0),
                line_height: (0.8, 2.5),
            },
        }
    }
}

/// Inclusive numeric bounds of a role. Weight is always [`WEIGHT_RANGE`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FontLimits {
    pub size: (f32, f32),
    pub line_height: (f32, f32),
}

/// CSS weight bounds, shared by every role.
pub const WEIGHT_RANGE: (u32, u32) = (100, 900);

/// A role's typography as configured, before resolution.
#[derive(Clone, Debug, PartialEq)]
pub struct FontInput {
    /// Family name or CSS-style stack (`"Fira Code", Menlo, monospace`);
    /// empty means the role default.
    pub family: String,
    pub size: f32,
    pub weight: u32,
    /// Line height as a multiple of the font size.
    pub line_height: f32,
    pub ligatures: bool,
    /// User fallback families, tried in order after the chosen family and
    /// before the role's built-in glyph fallbacks. Names that are not installed
    /// are skipped and reported in [`FontSpec::missing_fallbacks`].
    pub fallbacks: Vec<String>,
}

/// The three roles' configured typography.
#[derive(Clone, Debug, PartialEq)]
pub struct TypographyInput {
    pub ui: FontInput,
    pub editor: FontInput,
    pub terminal: FontInput,
}

impl Default for TypographyInput {
    fn default() -> Self {
        Self {
            ui: FontRole::Ui.defaults(),
            editor: FontRole::Editor.defaults(),
            terminal: FontRole::Terminal.defaults(),
        }
    }
}

/// A role's typography after resolution; safe to hand to the text system.
#[derive(Clone, Debug, PartialEq)]
pub struct FontSpec {
    /// One concrete family (installed or bundled).
    pub family: String,
    /// Glyph-level fallbacks, in order: the user's installed fallbacks, the
    /// other installed families of the stack, then the role's built-in ones.
    pub fallbacks: Vec<String>,
    pub size: f32,
    /// CSS weight, 100–900.
    pub weight: u16,
    /// Line height as a multiple of the font size.
    pub line_height: f32,
    pub ligatures: bool,
    /// The configured family that was not installed and was replaced; `None`
    /// when the configured family (or the role default) is in use.
    pub missing_family: Option<String>,
    /// The configured [`FontInput::fallbacks`] that are not installed, in
    /// configured order. Empty when every configured fallback is available.
    pub missing_fallbacks: Vec<String>,
}

impl FontSpec {
    /// The GPUI [`gpui::Font`] for this spec: resolved family, weight, the
    /// ligature feature flag and glyph fallbacks. The only place a `Font` is
    /// built from typography.
    pub fn to_font(&self) -> gpui::Font {
        gpui::Font {
            features: if self.ligatures {
                gpui::FontFeatures::default()
            } else {
                gpui::FontFeatures::disable_ligatures()
            },
            fallbacks: Some(gpui::FontFallbacks::from_fonts(self.fallbacks.clone())),
            weight: gpui::FontWeight(f32::from(self.weight)),
            ..gpui::font(self.family.clone())
        }
    }

    /// The bold face of this spec: at least weight 700, heavier if the
    /// configured weight already is (terminal bold cells).
    pub fn to_bold_font(&self) -> gpui::Font {
        gpui::Font {
            weight: gpui::FontWeight(f32::from(self.weight.max(700))),
            ..self.to_font()
        }
    }

    /// Line height in px for `size`, never below 1.
    pub fn line_height_px(&self, size: f32) -> f32 {
        (size * self.line_height).ceil().max(1.0)
    }
}

/// The three roles' resolved typography — the single copy the app reads
/// (carried by [`crate::ThemeMetrics`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Typography {
    pub ui: FontSpec,
    pub editor: FontSpec,
    pub terminal: FontSpec,
}

impl Typography {
    pub fn get(&self, role: FontRole) -> &FontSpec {
        match role {
            FontRole::Ui => &self.ui,
            FontRole::Editor => &self.editor,
            FontRole::Terminal => &self.terminal,
        }
    }

    /// Resolve all three roles.
    pub fn resolve(input: &TypographyInput, installed: &dyn Fn(&str) -> Option<String>) -> Self {
        Self {
            ui: resolve(FontRole::Ui, &input.ui, installed),
            editor: resolve(FontRole::Editor, &input.editor, installed),
            terminal: resolve(FontRole::Terminal, &input.terminal, installed),
        }
    }
}

impl Default for Typography {
    /// Role defaults with every bundled family assumed installed.
    fn default() -> Self {
        Self::resolve(&TypographyInput::default(), &|name| Some(name.to_string()))
    }
}

/// Legacy family names that now mean another bundled family. `Inter Variable`
/// was the bundled UI family before ADR 0017 replaced the variable files with
/// static instances. Removal: when no released build can have written it into
/// a user's settings file.
const FAMILY_ALIASES: &[(&str, &str)] = &[("Inter Variable", "Inter")];

/// Split a CSS-style family list into trimmed, unquoted names. Unterminated
/// quotes keep their text (a half-typed name is still a name).
pub fn parse_family_stack(stack: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = stack.trim();
    while !rest.is_empty() {
        let (name, tail) = match rest.chars().next() {
            Some(q @ ('"' | '\'')) => {
                let body = &rest[1..];
                match body.find(q) {
                    Some(end) => (&body[..end], body[end + 1..].trim_start()),
                    None => (body, ""),
                }
            }
            _ => match rest.find(',') {
                Some(end) => (&rest[..end], &rest[end..]),
                None => (rest, ""),
            },
        };
        let name = name.trim();
        if !name.is_empty() {
            out.push(name.to_string());
        }
        rest = tail.trim_start_matches(',').trim_start();
    }
    out
}

/// Map a CSS generic family to a concrete name for `role`, or return `None`
/// if `name` is an ordinary family.
fn generic_family(role: FontRole, name: &str) -> Option<&'static str> {
    match name.to_ascii_lowercase().as_str() {
        "system-ui" | "-apple-system" | "sans-serif" | "ui-sans-serif" => Some(".SystemUIFont"),
        "monospace" | "ui-monospace" => Some(MONO_FONT_FAMILY),
        "serif" | "ui-serif" | "cursive" | "fantasy" => Some(role.default_family()),
        _ => None,
    }
}

/// The name to look up for a requested family, and whether it was a CSS
/// generic. A generic maps to a concrete name, a legacy name to its bundled
/// replacement, anything else stands for itself.
fn lookup_name(role: FontRole, requested: &str) -> (&str, bool) {
    if let Some(generic) = generic_family(role, requested) {
        return (generic, true);
    }
    let name = FAMILY_ALIASES
        .iter()
        .find(|(from, _)| from.eq_ignore_ascii_case(requested))
        .map(|(_, to)| *to)
        .unwrap_or(requested);
    (name, false)
}

/// Resolve one role. `installed(name)` returns the canonical installed
/// spelling of a family (case-insensitive match) or `None`.
pub fn resolve(
    role: FontRole,
    input: &FontInput,
    installed: &dyn Fn(&str) -> Option<String>,
) -> FontSpec {
    let limits = role.limits();
    let stack = parse_family_stack(&input.family);

    let mut chosen: Option<String> = None;
    let mut extra: Vec<String> = Vec::new();
    // The first concrete (non-generic) family the user asked for, if it is not
    // installed — reported so the Settings row can say so.
    let mut missing_family: Option<String> = None;
    let mut seen_concrete = false;
    for requested in &stack {
        let (name, generic) = lookup_name(role, requested);
        let found = installed(name);
        if !generic && !seen_concrete {
            seen_concrete = true;
            if found.is_none() {
                missing_family = Some(requested.clone());
            }
        }
        let Some(found) = found else {
            continue;
        };
        if chosen.is_none() {
            chosen = Some(found);
        } else if !extra.contains(&found) {
            extra.push(found);
        }
    }

    let mut user: Vec<String> = Vec::new();
    let mut missing_fallbacks: Vec<String> = Vec::new();
    for requested in input.fallbacks.iter().map(|name| name.trim()) {
        if requested.is_empty() {
            continue;
        }
        match installed(lookup_name(role, requested).0) {
            Some(found) => user.push(found),
            None => missing_fallbacks.push(requested.to_string()),
        }
    }

    let family = chosen.unwrap_or_else(|| role.default_family().to_string());
    let mut fallbacks: Vec<String> = Vec::new();
    let built_in = role.glyph_fallbacks().iter().map(|name| name.to_string());
    for name in user.into_iter().chain(extra).chain(built_in) {
        if name != family && !fallbacks.contains(&name) {
            fallbacks.push(name);
        }
    }

    FontSpec {
        family,
        fallbacks,
        size: input.size.clamp(limits.size.0, limits.size.1),
        weight: input.weight.clamp(WEIGHT_RANGE.0, WEIGHT_RANGE.1) as u16,
        line_height: input
            .line_height
            .clamp(limits.line_height.0, limits.line_height.1),
        ligatures: input.ligatures,
        missing_family,
        missing_fallbacks,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn installed(names: &'static [&'static str]) -> impl Fn(&str) -> Option<String> {
        move |wanted| {
            names
                .iter()
                .find(|n| n.eq_ignore_ascii_case(wanted))
                .map(|n| (*n).to_string())
        }
    }

    fn input(family: &str) -> FontInput {
        FontInput {
            family: family.to_string(),
            ..FontRole::Editor.defaults()
        }
    }

    #[test]
    fn stack_parsing_handles_quotes_commas_and_blanks() {
        assert_eq!(
            parse_family_stack("\"JetBrains Mono\", SFMono-Regular, Menlo, monospace"),
            ["JetBrains Mono", "SFMono-Regular", "Menlo", "monospace"]
        );
        assert_eq!(
            parse_family_stack("'Fira Code', monospace"),
            ["Fira Code", "monospace"]
        );
        assert_eq!(parse_family_stack("Fira Code"), ["Fira Code"]);
        assert_eq!(parse_family_stack("  "), Vec::<String>::new());
        assert_eq!(parse_family_stack("\"unterminated"), ["unterminated"]);
        assert_eq!(parse_family_stack(",, A ,, B,"), ["A", "B"]);
    }

    #[test]
    fn the_shipped_ui_stack_resolves_to_the_bundled_family() {
        // The pre-ADR-0017 default; matched nothing in GPUI and rendered in Lilex.
        let spec = resolve(
            FontRole::Ui,
            &FontInput {
                family: "\"Inter Variable\", sans-serif".into(),
                ..FontRole::Ui.defaults()
            },
            &installed(&["Inter", ".SystemUIFont"]),
        );
        assert_eq!(spec.family, "Inter");
        assert_eq!(spec.missing_family, None);
    }

    #[test]
    fn first_installed_family_wins_and_later_ones_become_fallbacks() {
        let spec = resolve(
            FontRole::Editor,
            &input("\"Fira Code\", \"JetBrains Mono\", Menlo"),
            &installed(&["JetBrains Mono", "Menlo"]),
        );
        assert_eq!(spec.family, "JetBrains Mono");
        assert!(spec.fallbacks.contains(&"Menlo".to_string()));
        assert_eq!(spec.missing_family.as_deref(), Some("Fira Code"));
    }

    #[test]
    fn unknown_family_falls_back_to_the_role_default_and_says_so() {
        let spec = resolve(FontRole::Terminal, &input("Nope Sans"), &installed(&[]));
        assert_eq!(spec.family, MONO_FONT_FAMILY);
        assert_eq!(spec.missing_family.as_deref(), Some("Nope Sans"));
    }

    #[test]
    fn empty_family_is_the_role_default_without_a_warning() {
        for role in FontRole::ALL {
            let spec = resolve(role, &input(""), &installed(&[]));
            assert_eq!(spec.family, role.default_family());
            assert_eq!(spec.missing_family, None);
        }
    }

    #[test]
    fn family_match_is_case_insensitive_and_returns_the_canonical_spelling() {
        let spec = resolve(
            FontRole::Editor,
            &input("fira code"),
            &installed(&["Fira Code"]),
        );
        assert_eq!(spec.family, "Fira Code");
        assert_eq!(spec.missing_family, None);
    }

    #[test]
    fn generics_map_to_system_or_bundled_families() {
        let ui = resolve(
            FontRole::Ui,
            &input("sans-serif"),
            &installed(&[".SystemUIFont"]),
        );
        assert_eq!(ui.family, ".SystemUIFont");
        let mono = resolve(
            FontRole::Editor,
            &input("monospace"),
            &installed(&["JetBrains Mono"]),
        );
        assert_eq!(mono.family, "JetBrains Mono");
        assert_eq!(mono.missing_family, None);
    }

    #[test]
    fn numbers_are_clamped_per_role() {
        let spec = resolve(
            FontRole::Terminal,
            &FontInput {
                family: String::new(),
                size: 500.0,
                weight: 5,
                line_height: 0.1,
                ligatures: false,
                fallbacks: Vec::new(),
            },
            &installed(&[]),
        );
        assert_eq!(spec.size, 72.0);
        assert_eq!(spec.weight, 100);
        assert_eq!(spec.line_height, 0.8);
        assert!(!spec.ligatures);
    }

    #[test]
    fn default_typography_uses_bundled_families_and_reference_metrics() {
        let t = Typography::default();
        assert_eq!(t.ui.family, "Inter");
        assert_eq!(t.editor.family, "JetBrains Mono");
        assert_eq!(t.terminal.family, "JetBrains Mono");
        assert_eq!(
            (t.ui.size, t.editor.size, t.terminal.size),
            (13.0, 13.0, 14.0)
        );
        assert_eq!(t.terminal.line_height, 1.05);
        assert_eq!(t.editor.line_height, 1.55);
        for role in FontRole::ALL {
            assert_eq!(t.get(role).weight, 400);
            assert!(t.get(role).ligatures);
            assert_eq!(t.get(role).missing_family, None);
        }
    }

    fn with_fallbacks(family: &str, fallbacks: &[&str]) -> FontInput {
        FontInput {
            fallbacks: fallbacks.iter().map(|name| name.to_string()).collect(),
            ..input(family)
        }
    }

    #[test]
    fn user_fallbacks_come_before_the_built_in_glyph_fallbacks() {
        let spec = resolve(
            FontRole::Terminal,
            &with_fallbacks("JetBrains Mono", &["Symbols Nerd Font", "Menlo"]),
            &installed(&[
                "JetBrains Mono",
                "Symbols Nerd Font",
                "Menlo",
                "SFMono-Regular",
            ]),
        );
        assert_eq!(
            spec.fallbacks,
            ["Symbols Nerd Font", "Menlo", "SFMono-Regular"],
            "user order first, built-in Menlo is not repeated"
        );
        assert!(spec.missing_fallbacks.is_empty());
    }

    #[test]
    fn uninstalled_user_fallbacks_are_skipped_and_reported_in_order() {
        let spec = resolve(
            FontRole::Terminal,
            &with_fallbacks(
                "JetBrains Mono",
                &["Not Installed A", "Menlo", "Not Installed B"],
            ),
            &installed(&["JetBrains Mono", "Menlo"]),
        );
        assert!(!spec
            .fallbacks
            .iter()
            .any(|f| f.starts_with("Not Installed")));
        assert_eq!(spec.fallbacks, ["Menlo", "SFMono-Regular"]);
        assert_eq!(
            spec.missing_fallbacks,
            ["Not Installed A", "Not Installed B"]
        );
    }

    #[test]
    fn user_fallbacks_match_case_insensitively_and_never_repeat_the_family() {
        let spec = resolve(
            FontRole::Editor,
            &with_fallbacks("JetBrains Mono", &["jetbrains mono", "menlo", "  "]),
            &installed(&["JetBrains Mono", "Menlo"]),
        );
        assert_eq!(spec.family, "JetBrains Mono");
        assert_eq!(spec.fallbacks, ["Menlo", "SFMono-Regular"]);
        assert!(
            spec.missing_fallbacks.is_empty(),
            "blank entries are ignored"
        );
    }

    #[test]
    fn empty_user_fallbacks_keep_the_built_in_chain() {
        let spec = resolve(
            FontRole::Terminal,
            &input("JetBrains Mono"),
            &installed(&["JetBrains Mono", "Menlo"]),
        );
        assert_eq!(spec.fallbacks, ["SFMono-Regular", "Menlo"]);
        assert!(spec.missing_fallbacks.is_empty());
    }

    #[test]
    fn line_height_px_rounds_up_and_floors_at_one() {
        let spec = Typography::default().terminal;
        assert_eq!(spec.line_height_px(14.0), 15.0);
        assert_eq!(spec.line_height_px(0.0), 1.0);
    }
}
