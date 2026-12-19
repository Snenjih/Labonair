// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Typed design tokens for the Labonair UI.
//!
//! Base palette colors follow the frozen reference stylesheet. Labonair's
//! native surface opacity and radius choices are maintained here as semantic
//! tokens. Colors are stored as [`gpui::Hsla`], converted once from their
//! original Oklch notation by [`crate::color::oklch`].

use std::time::Duration;

use gpui::Hsla;

use crate::color::{parse_color, transparent};

/// The complete set of design tokens for one theme variant.
#[derive(Debug, Clone, PartialEq)]
pub struct Theme {
    /// `true` for the dark variant, `false` for light.
    pub is_dark: bool,
    pub core: CoreColors,
    pub sidebar: SidebarColors,
    pub surface: SurfaceColors,
    pub float: FloatColors,
    pub border: BorderVariants,
    pub status: StatusColors,
    pub diff: DiffColors,
    pub interaction: InteractionColors,
    pub terminal: TerminalPalette,
    pub syntax: SyntaxColors,
    pub editor: EditorColors,
    pub scrollbar: ScrollbarColors,
    pub radius: RadiusScale,
    pub shadows: Shadows,
    pub animation: Animation,
}

/// Core shadcn-style surface/control colors and their foreground pairs.
#[derive(Debug, Clone, PartialEq)]
pub struct CoreColors {
    pub background: Hsla,
    pub foreground: Hsla,
    pub card: Hsla,
    pub card_foreground: Hsla,
    pub popover: Hsla,
    pub popover_foreground: Hsla,
    pub primary: Hsla,
    pub primary_foreground: Hsla,
    pub secondary: Hsla,
    pub secondary_foreground: Hsla,
    pub muted: Hsla,
    pub muted_foreground: Hsla,
    pub accent: Hsla,
    pub accent_foreground: Hsla,
    pub destructive: Hsla,
    pub destructive_foreground: Hsla,
    pub border: Hsla,
    pub input: Hsla,
    pub ring: Hsla,
    /// `--chart-1` .. `--chart-5`.
    pub charts: [Hsla; 5],
}

/// Sidebar-specific colors (`--sidebar-*`).
#[derive(Debug, Clone, PartialEq)]
pub struct SidebarColors {
    pub background: Hsla,
    pub foreground: Hsla,
    pub primary: Hsla,
    pub primary_foreground: Hsla,
    pub accent: Hsla,
    pub accent_foreground: Hsla,
    pub border: Hsla,
    pub ring: Hsla,
}

/// Window-chrome surface tokens.
#[derive(Debug, Clone, PartialEq)]
pub struct SurfaceColors {
    pub toolbar: Hsla,
    pub title_bar: Hsla,
    pub status_bar: Hsla,
    /// Hover on an already-hovered fill (e.g. the × in a hovered tab).
    pub hover_strong: Hsla,
    /// The selected/active fill — the one Ciel active state: rows, tabs,
    /// nav items and toggles read as "current" through this fill plus a
    /// semibold label, never an accent tint.
    pub sunken: Hsla,
    /// The neutral high-contrast primary-action fill (`--action-surface`).
    pub action: Hsla,
    pub action_foreground: Hsla,
    pub action_hover: Hsla,
    pub action_active: Hsla,
}

/// The floating layer: a gradient **canvas** behind the window, **cards**
/// (panes, docks) that float on it, and the neutral **state** overlays every
/// control uses for hover and press.
///
/// Every value is a plain colour a theme can replace. A theme that wants the
/// flat look sets the four canvas stops to one colour and the card fills to
/// `background`; nothing else in the UI depends on the gradient.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FloatColors {
    /// The canvas gradient, top to bottom (`canvas_top` → `canvas_mid` over the
    /// first 38 %, → `canvas_low` over the next 32 %, → `canvas_bottom`).
    pub canvas_top: Hsla,
    pub canvas_mid: Hsla,
    pub canvas_low: Hsla,
    pub canvas_bottom: Hsla,
    /// A horizontal wash from 35 % of the width to the right edge.
    pub canvas_tint: Hsla,
    /// The fill of a floating card (pane, dock) at rest and while focused.
    pub pane: Hsla,
    pub pane_focused: Hsla,
    /// The 1 px rim of a card at rest and while focused.
    pub pane_border: Hsla,
    pub pane_border_focused: Hsla,
    /// The selected floating tab fill.
    pub tab_active: Hsla,
    /// Neutral hover / pressed overlays for borderless controls. Alpha black on
    /// light, alpha white on dark, so they work on any surface.
    pub hover: Hsla,
    pub pressed: Hsla,
}

/// How surface fills relate to what is painted behind them.
///
/// This is the single switch behind the Classic/Glassy interface style and the
/// background image: [`VibrancyLayer::resolve`] maps a material plus a semantic
/// layer to an alpha. `bool` converts for callers that only know the
/// `appearance.translucentSurfaces` setting (`true` = [`Self::Glassy`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SurfaceMaterial {
    /// Opaque, fill-contrast Ciel surfaces (Classic, no background image).
    #[default]
    Opaque,
    /// Surfaces over the native window blur (Glassy, no background image).
    Glassy(u8),
    /// Classic with a background image: no native blur behind, so the fills
    /// carry just enough transparency to let the image read through.
    ImageClassic,
    /// Glassy with a background image: the image sits over the native blur and
    /// the fills are the most transparent.
    ImageGlassy(u8),
}

/// Default glass transparency (`appearance.glassTransparency`, 0–100): the
/// strength at which the [`VibrancyLayer`] tables apply unscaled.
pub const GLASS_TRANSPARENCY_DEFAULT: u8 = 30;

impl SurfaceMaterial {
    /// Pick the material from the independent inputs; `glass` is the 0–100
    /// glass transparency and only matters when `glassy`.
    pub fn new(glassy: bool, background_image: bool, glass: u8) -> Self {
        match (glassy, background_image) {
            (false, false) => Self::Opaque,
            (true, false) => Self::Glassy(glass),
            (false, true) => Self::ImageClassic,
            (true, true) => Self::ImageGlassy(glass),
        }
    }

    /// Whether a background image is showing through the surfaces.
    pub fn has_image(self) -> bool {
        matches!(self, Self::ImageClassic | Self::ImageGlassy(_))
    }
}

/// Role-based opacity for surfaces layered over GPUI's native blurred window
/// background and/or the background image. Solid theme colors remain the source
/// hue; this scale controls how much of the layer behind each surface remains
/// visible through it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VibrancyLayer {
    /// Main content surfaces: workspace area, editor.
    Canvas,
    Toolbar,
    Sidebar,
    Card,
    Popover,
    Control,
    Divider,
    /// The terminal surface fill; matches `Canvas` so terminals are as glassy as
    /// the rest of the app (on top of the terminal's own opacity setting).
    Terminal,
}

impl VibrancyLayer {
    /// The foreground material opacity for this semantic surface role over the
    /// native blur ([`SurfaceMaterial::Glassy`]).
    pub const fn opacity(self) -> f32 {
        match self {
            Self::Canvas => 0.92,
            Self::Toolbar => 0.82,
            Self::Sidebar => 0.86,
            Self::Card => 0.94,
            Self::Popover => 0.97,
            Self::Control => 0.94,
            Self::Divider => 0.56,
            Self::Terminal => 0.92,
        }
    }

    /// The material opacity for this role in `material`.
    ///
    /// With a background image the large surfaces (`Canvas`, `Toolbar`,
    /// `Sidebar`, `Terminal`) step down to ~0.78 in Classic and ~0.6 in Glassy
    /// so the image reads through them; floating layers (`Popover`) stay near
    /// opaque so menus remain readable on any image, and controls/cards keep
    /// enough fill to hold their text. Dividers do not change.
    pub fn opacity_in(self, material: SurfaceMaterial) -> f32 {
        match material {
            SurfaceMaterial::Opaque => 1.0,
            SurfaceMaterial::Glassy(glass) => self.glass_scaled(self.opacity(), glass),
            SurfaceMaterial::ImageClassic => match self {
                Self::Canvas | Self::Toolbar | Self::Sidebar => 0.78,
                Self::Terminal => 0.74,
                Self::Card => 0.86,
                Self::Popover => 0.97,
                Self::Control => 0.88,
                Self::Divider => 0.56,
            },
            SurfaceMaterial::ImageGlassy(glass) => self.glass_scaled(
                match self {
                    Self::Canvas | Self::Toolbar | Self::Sidebar => 0.6,
                    Self::Terminal => 0.55,
                    Self::Card => 0.74,
                    Self::Popover => 0.94,
                    Self::Control => 0.8,
                    Self::Divider => 0.5,
                },
                glass,
            ),
        }
    }

    /// Scale how far `base` sits below fully opaque by `glass` relative to
    /// [`GLASS_TRANSPARENCY_DEFAULT`] (0 = opaque, default = `base`). Dividers
    /// never change and nothing drops below 0.2 so text stays legible.
    fn glass_scaled(self, base: f32, glass: u8) -> f32 {
        if self == Self::Divider {
            return base;
        }
        let k = f32::from(glass.min(100)) / f32::from(GLASS_TRANSPARENCY_DEFAULT);
        (1.0 - (1.0 - base) * k).max(0.2)
    }

    /// Resolve the surface color for this role. With an opaque material (the
    /// Ciel default — fully opaque, fill-contrast surfaces) the theme color is
    /// returned untouched; otherwise this role's material opacity is applied
    /// without changing the theme color itself. Accepts a plain `bool`
    /// (`appearance.translucentSurfaces`) or a [`SurfaceMaterial`].
    pub fn resolve(self, color: Hsla, material: impl Into<SurfaceMaterial>) -> Hsla {
        match material.into() {
            SurfaceMaterial::Opaque => color,
            material => color.opacity(self.opacity_in(material)),
        }
    }

    /// Opacity of one of **two stacked** layers (a floating card over the
    /// window canvas) such that the pair composites to this role's
    /// [`opacity_in`](Self::opacity_in): `1 - (1 - a)^2 = opacity`. Two layers
    /// that each used the full opacity would compound to near-opaque and hide
    /// the glass in the Comfortable layout.
    pub fn stacked_opacity_in(self, material: impl Into<SurfaceMaterial>) -> f32 {
        1.0 - (1.0 - self.opacity_in(material.into())).sqrt()
    }

    /// [`resolve`](Self::resolve) for a layer that sits on the canvas card
    /// stack (see [`stacked_opacity_in`](Self::stacked_opacity_in)).
    pub fn resolve_stacked(self, color: Hsla, material: impl Into<SurfaceMaterial>) -> Hsla {
        match material.into() {
            SurfaceMaterial::Opaque => color,
            material => color.opacity(self.stacked_opacity_in(material)),
        }
    }
}

/// Border variant tokens (`--border-*`).
#[derive(Debug, Clone, PartialEq)]
pub struct BorderVariants {
    pub variant: Hsla,
    pub focused: Hsla,
    pub selected: Hsla,
    pub transparent: Hsla,
    pub disabled: Hsla,
    /// `--line-strong`: popover/dialog hairlines and active segment rings.
    pub strong: Hsla,
    /// `--line-subtle`: row separators inside a filled group.
    pub subtle: Hsla,
}

/// Semantic status colors.
#[derive(Debug, Clone, PartialEq)]
pub struct StatusColors {
    pub modified: Hsla,
    pub error: Hsla,
    pub warning: Hsla,
    pub info: Hsla,
    pub hint: Hsla,
    pub success: Hsla,
}

/// Diff hunk roles such as `editor_diff_hunk_*` and `version_control_word_*`.
/// `None` derives the
/// role from the status colors at use time, so a theme that only changes
/// `success` / `error` still gets matching diff tones.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DiffColors {
    pub added_background: Option<Hsla>,
    pub added_hollow_background: Option<Hsla>,
    pub added_hollow_border: Option<Hsla>,
    pub added_word: Option<Hsla>,
    pub deleted_background: Option<Hsla>,
    pub deleted_hollow_background: Option<Hsla>,
    pub deleted_hollow_border: Option<Hsla>,
    pub deleted_word: Option<Hsla>,
}

/// The four colors of one side (added / deleted) of a diff hunk once the
/// theme's overrides and the derived defaults are merged.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DiffSideColors {
    pub background: Hsla,
    pub hollow_background: Hsla,
    pub hollow_border: Hsla,
    pub word: Hsla,
}

impl DiffColors {
    /// `(added, deleted)` colors: an override wins, otherwise the role is the
    /// status color at a fixed alpha (stronger fills on light themes).
    pub fn resolve(&self, status: &StatusColors, dark: bool) -> (DiffSideColors, DiffSideColors) {
        let (fill, hollow_fill, outline, word) = if dark {
            (0.14, 0.05, 0.45, 0.35)
        } else {
            (0.18, 0.07, 0.55, 0.30)
        };
        let side = |base: Hsla, over: [Option<Hsla>; 4]| DiffSideColors {
            background: over[0].unwrap_or_else(|| base.opacity(fill)),
            hollow_background: over[1].unwrap_or_else(|| base.opacity(hollow_fill)),
            hollow_border: over[2].unwrap_or_else(|| base.opacity(outline)),
            word: over[3].unwrap_or_else(|| base.opacity(word)),
        };
        (
            side(
                status.success,
                [
                    self.added_background,
                    self.added_hollow_background,
                    self.added_hollow_border,
                    self.added_word,
                ],
            ),
            side(
                status.error,
                [
                    self.deleted_background,
                    self.deleted_hollow_background,
                    self.deleted_hollow_border,
                    self.deleted_word,
                ],
            ),
        )
    }
}

/// Token-class colors of the editor. `None` derives the role from the UI colors.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SyntaxColors {
    pub comment: Option<Hsla>,
    pub keyword: Option<Hsla>,
    pub function: Option<Hsla>,
    pub macro_: Option<Hsla>,
    pub type_: Option<Hsla>,
    pub constructor: Option<Hsla>,
    pub namespace: Option<Hsla>,
    pub string: Option<Hsla>,
    pub escape: Option<Hsla>,
    pub number: Option<Hsla>,
    pub boolean: Option<Hsla>,
    pub constant: Option<Hsla>,
    pub property: Option<Hsla>,
    pub variable: Option<Hsla>,
    pub parameter: Option<Hsla>,
    pub operator: Option<Hsla>,
    pub punctuation: Option<Hsla>,
    pub tag: Option<Hsla>,
    pub attribute: Option<Hsla>,
    pub label: Option<Hsla>,
}

/// [`SyntaxColors`] with every role filled in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SyntaxPalette {
    pub comment: Hsla,
    pub keyword: Hsla,
    pub function: Hsla,
    pub macro_: Hsla,
    pub type_: Hsla,
    pub constructor: Hsla,
    pub namespace: Hsla,
    pub string: Hsla,
    pub escape: Hsla,
    pub number: Hsla,
    pub boolean: Hsla,
    pub constant: Hsla,
    pub property: Hsla,
    pub variable: Hsla,
    pub parameter: Hsla,
    pub operator: Hsla,
    pub punctuation: Hsla,
    pub tag: Hsla,
    pub attribute: Hsla,
    pub label: Hsla,
}

/// Editor surface and decoration colors. `None` derives the role from the UI colors.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EditorColors {
    pub background: Option<Hsla>,
    pub foreground: Option<Hsla>,
    pub gutter_background: Option<Hsla>,
    pub line_number: Option<Hsla>,
    pub active_line_number: Option<Hsla>,
    pub active_line: Option<Hsla>,
    pub indent_guide: Option<Hsla>,
    pub invisible: Option<Hsla>,
    pub selection_match: Option<Hsla>,
    pub bracket_match: Option<Hsla>,
    pub search_match: Option<Hsla>,
    pub search_match_active: Option<Hsla>,
    pub caret: Option<Hsla>,
}

/// [`EditorColors`] with every role filled in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EditorSurface {
    pub background: Hsla,
    pub foreground: Hsla,
    pub gutter_background: Hsla,
    pub line_number: Hsla,
    pub active_line_number: Hsla,
    pub active_line: Hsla,
    pub indent_guide: Hsla,
    pub invisible: Hsla,
    pub selection_match: Hsla,
    pub bracket_match: Hsla,
    pub search_match: Hsla,
    pub search_match_active: Hsla,
    pub caret: Hsla,
}

/// Scrollbar colors. `None` derives the role from the UI colors.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ScrollbarColors {
    pub thumb: Option<Hsla>,
    pub thumb_hover: Option<Hsla>,
}

/// [`ScrollbarColors`] with every role filled in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScrollbarPalette {
    pub thumb: Hsla,
    pub thumb_hover: Hsla,
}

impl Theme {
    /// The theme's `syntax` colors over their derived defaults.
    pub fn syntax_palette(&self) -> SyntaxPalette {
        let (c, s) = (&self.core, &self.status);
        let o = &self.syntax;
        SyntaxPalette {
            comment: o.comment.unwrap_or(c.muted_foreground),
            keyword: o.keyword.unwrap_or(c.primary),
            function: o.function.unwrap_or(c.accent),
            macro_: o.macro_.unwrap_or(c.accent),
            type_: o.type_.unwrap_or(s.info),
            constructor: o.constructor.unwrap_or(s.info),
            namespace: o.namespace.unwrap_or(s.info),
            string: o.string.unwrap_or(s.success),
            escape: o.escape.unwrap_or(s.warning),
            number: o.number.unwrap_or(s.warning),
            boolean: o.boolean.unwrap_or(s.warning),
            constant: o.constant.unwrap_or(s.warning),
            property: o.property.unwrap_or(c.foreground),
            variable: o.variable.unwrap_or(c.foreground),
            parameter: o.parameter.unwrap_or(c.foreground),
            operator: o.operator.unwrap_or(c.muted_foreground),
            punctuation: o.punctuation.unwrap_or(c.muted_foreground),
            tag: o.tag.unwrap_or(c.primary),
            attribute: o.attribute.unwrap_or(c.accent),
            label: o.label.unwrap_or(s.error),
        }
    }
    /// The theme's `editor` colors over their derived defaults.
    pub fn editor_surface(&self) -> EditorSurface {
        let c = &self.core;
        let o = &self.editor;
        EditorSurface {
            background: o.background.unwrap_or(c.background),
            foreground: o.foreground.unwrap_or(c.foreground),
            gutter_background: o.gutter_background.unwrap_or(c.card),
            line_number: o.line_number.unwrap_or(c.muted_foreground),
            active_line_number: o.active_line_number.unwrap_or(c.foreground),
            active_line: o.active_line.unwrap_or(c.foreground.opacity(0.04)),
            indent_guide: o.indent_guide.unwrap_or(c.muted_foreground.opacity(0.25)),
            invisible: o.invisible.unwrap_or(c.muted_foreground.opacity(0.7)),
            selection_match: o.selection_match.unwrap_or(c.accent.opacity(0.12)),
            bracket_match: o.bracket_match.unwrap_or(c.accent.opacity(0.28)),
            search_match: o.search_match.unwrap_or(c.accent.opacity(0.18)),
            search_match_active: o.search_match_active.unwrap_or(c.accent.opacity(0.45)),
            caret: o.caret.unwrap_or(c.accent),
        }
    }
    /// The theme's `scrollbar` colors over their derived defaults.
    pub fn scrollbar_palette(&self) -> ScrollbarPalette {
        let c = &self.core;
        let o = &self.scrollbar;
        ScrollbarPalette {
            thumb: o.thumb.unwrap_or(c.foreground.opacity(0.22)),
            thumb_hover: o.thumb_hover.unwrap_or(c.foreground.opacity(0.34)),
        }
    }
}

/// UI interaction colors.
#[derive(Debug, Clone, PartialEq)]
pub struct InteractionColors {
    pub cursor: Hsla,
    pub selection: Hsla,
}

/// One ANSI color group of 8 (used for the normal, bright and dim rows).
#[derive(Debug, Clone, PartialEq)]
pub struct AnsiColors {
    pub black: Hsla,
    pub red: Hsla,
    pub green: Hsla,
    pub yellow: Hsla,
    pub blue: Hsla,
    pub magenta: Hsla,
    pub cyan: Hsla,
    pub white: Hsla,
}

/// The full terminal color palette (`--terminal-*`).
#[derive(Debug, Clone, PartialEq)]
pub struct TerminalPalette {
    pub background: Hsla,
    pub foreground: Hsla,
    pub bright_foreground: Hsla,
    pub dim_foreground: Hsla,
    pub normal: AnsiColors,
    pub bright: AnsiColors,
    pub dim: AnsiColors,
    /// `--cursor` — mirrored here so terminal rendering has a local reference.
    pub cursor: Hsla,
    /// `--selection` — same.
    pub selection: Hsla,
}

/// Corner-radius scale in logical pixels (Ciel): `sm` 4 · `md` 8 · `lg` 12 ·
/// `xl` 14 · `xl2` 20 · `xl3` 22 (message bubble) · `xl4` 30 (modal). Controls
/// use `md`; panels, popovers and tiles `lg`–`xl`; the fixed window radius is
/// not part of the scale.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RadiusScale {
    /// `--radius` itself (== `lg`).
    pub base: f32,
    pub sm: f32,
    pub md: f32,
    pub lg: f32,
    pub xl: f32,
    pub xl2: f32,
    pub xl3: f32,
    pub xl4: f32,
    /// `--window-radius` — fixed 12px, not part of the scale.
    pub window: f32,
}

impl RadiusScale {
    /// The Ciel radius scale.
    pub const fn ciel() -> Self {
        Self {
            base: 12.0,
            sm: 4.0,
            md: 8.0,
            lg: 12.0,
            xl: 14.0,
            xl2: 20.0,
            xl3: 22.0,
            xl4: 30.0,
            window: 12.0,
        }
    }

    /// Every rounded-corner value multiplied by `factor` (the
    /// `corner_radius_scale` theme-setting). `window` is left untouched — it
    /// is the fixed `--window-radius`, not part of the tunable scale.
    pub fn scaled(self, factor: f32) -> Self {
        let f = factor.max(0.0);
        Self {
            base: self.base * f,
            sm: self.sm * f,
            md: self.md * f,
            lg: self.lg * f,
            xl: self.xl * f,
            xl2: self.xl2 * f,
            xl3: self.xl3 * f,
            xl4: self.xl4 * f,
            window: self.window,
        }
    }
}

/// A single CSS box-shadow layer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShadowLayer {
    pub x: f32,
    pub y: f32,
    pub blur: f32,
    pub spread: f32,
    pub color: Hsla,
}

/// Elevation shadows — each tier can have multiple stacked layers.
#[derive(Debug, Clone, PartialEq)]
pub struct Shadows {
    /// A raised control at rest: the active tab pill, a tile.
    pub row: Vec<ShadowLayer>,
    /// A floating card (pane, dock) at rest.
    pub pane: Vec<ShadowLayer>,
    /// The focused card: same geometry, stronger alpha.
    pub pane_focused: Vec<ShadowLayer>,
    /// Menus, dropdowns, tooltips, toasts.
    pub popover: Vec<ShadowLayer>,
    /// Dialogs and the command palette.
    pub modal: Vec<ShadowLayer>,
}

/// A [`Shadows`] tier as a `Copy` value (at most [`ShadowStack::MAX`] layers),
/// so it can ride along in the `Copy` ui-kit `Palette`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShadowStack {
    layers: [Option<ShadowLayer>; Self::MAX],
}

impl ShadowStack {
    pub const MAX: usize = 3;

    /// The first [`Self::MAX`] layers of `layers`.
    pub fn from_layers(layers: &[ShadowLayer]) -> Self {
        let mut out = [None; Self::MAX];
        for (slot, layer) in out.iter_mut().zip(layers) {
            *slot = Some(*layer);
        }
        Self { layers: out }
    }

    /// The stack as GPUI box shadows, ready for `.shadow(..)`.
    pub fn to_box_shadows(&self) -> Vec<gpui::BoxShadow> {
        self.layers
            .iter()
            .flatten()
            .map(|l| gpui::BoxShadow {
                color: l.color,
                offset: gpui::point(gpui::px(l.x), gpui::px(l.y)),
                blur_radius: gpui::px(l.blur),
                spread_radius: gpui::px(l.spread),
            })
            .collect()
    }
}

/// A cubic-bezier easing curve (`cubic-bezier(x1, y1, x2, y2)`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CubicBezier {
    pub x1: f32,
    pub y1: f32,
    pub x2: f32,
    pub y2: f32,
}

impl CubicBezier {
    /// Evaluate the curve's `y` for a linear time input `t` in `0..=1`.
    ///
    /// CSS `cubic-bezier` curves are parametric (control points `(0,0)`,
    /// `(x1,y1)`, `(x2,y2)`, `(1,1)`); this first solves the Bézier parameter
    /// `s` for which `x(s) == t` (Newton-Raphson, then bisection fallback) and
    /// returns `y(s)`. Used to drive GPUI [`Animation`](gpui) easing.
    pub fn eval(&self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        let cx = 3.0 * self.x1;
        let bx = 3.0 * (self.x2 - self.x1) - cx;
        let ax = 1.0 - cx - bx;
        let cy = 3.0 * self.y1;
        let by = 3.0 * (self.y2 - self.y1) - cy;
        let ay = 1.0 - cy - by;
        let sample_x = |s: f32| ((ax * s + bx) * s + cx) * s;
        let sample_dx = |s: f32| (3.0 * ax * s + 2.0 * bx) * s + cx;

        // Newton-Raphson.
        let mut s = t;
        for _ in 0..8 {
            let x = sample_x(s) - t;
            if x.abs() < 1e-5 {
                return (((ay * s + by) * s + cy) * s).clamp(0.0, 1.0);
            }
            let dx = sample_dx(s);
            if dx.abs() < 1e-6 {
                break;
            }
            s -= x / dx;
        }
        // Bisection fallback.
        let (mut lo, mut hi, mut s) = (0.0_f32, 1.0_f32, t);
        while lo < hi {
            let x = sample_x(s);
            if (x - t).abs() < 1e-5 {
                break;
            }
            if t > x {
                lo = s;
            } else {
                hi = s;
            }
            s = (hi - lo) * 0.5 + lo;
        }
        // GPUI debug-asserts the eased delta is within 0..=1; Newton can overshoot
        // `s` past 1 by an ulp (or a theme may use overshooting control points).
        (((ay * s + by) * s + cy) * s).clamp(0.0, 1.0)
    }
}

/// The `from` scale of the tab-in animation (`scale(0.86) → scale(1)`).
pub const TAB_IN_FROM_SCALE: f32 = 0.86;

/// Animation timing tokens.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Animation {
    pub dur_fast: Duration,
    pub dur_base: Duration,
    pub dur_slow: Duration,
    pub ease_premium: CubicBezier,
    pub ease_soft: CubicBezier,
}

impl Default for Animation {
    fn default() -> Self {
        Self {
            dur_fast: Duration::from_millis(120),
            dur_base: Duration::from_millis(160),
            dur_slow: Duration::from_millis(200),
            ease_premium: CubicBezier {
                x1: 0.16,
                y1: 1.0,
                x2: 0.3,
                y2: 1.0,
            },
            ease_soft: CubicBezier {
                x1: 0.4,
                y1: 0.0,
                x2: 0.2,
                y2: 1.0,
            },
        }
    }
}

/// One shadow layer in the colour `rgb` (0–255 per channel) at `alpha`.
fn shadow(x: f32, y: f32, blur: f32, spread: f32, rgb: [u8; 3], alpha: f32) -> ShadowLayer {
    ShadowLayer {
        x,
        y,
        blur,
        spread,
        color: rgba8(rgb, alpha),
    }
}

/// `rgb` (0–255 per channel) at `alpha` as an [`Hsla`].
fn rgba8(rgb: [u8; 3], alpha: f32) -> Hsla {
    let c = |v: u8| f32::from(v) / 255.0;
    let mut out: Hsla = gpui::Rgba {
        r: c(rgb[0]),
        g: c(rgb[1]),
        b: c(rgb[2]),
        a: alpha,
    }
    .into();
    out.a = alpha;
    out
}

/// Light shadows are tinted toward the canvas (a warm plum), never pure black:
/// pure black on a pastel canvas reads as dirt.
const LIGHT_SHADOW: [u8; 3] = [60, 40, 50];
const DARK_SHADOW: [u8; 3] = [0, 0, 0];

/// The shadow recipe of the floating layer. Every tier is a tight **contact**
/// layer plus a wide, soft **ambient** layer; the ambient layer's negative
/// spread keeps it from leaking past the card's edges. `rest` and `lift` are
/// the alphas of an unfocused and a focused/raised element.
fn shadow_tiers(rgb: [u8; 3], rest: f32, lift: f32) -> Shadows {
    Shadows {
        row: vec![
            shadow(0.0, 1.0, 2.0, 0.0, rgb, rest),
            shadow(0.0, 2.0, 8.0, 0.0, rgb, rest),
        ],
        pane: vec![
            shadow(0.0, 1.0, 2.0, 0.0, rgb, rest),
            shadow(0.0, 6.0, 22.0, -2.0, rgb, rest),
        ],
        pane_focused: vec![
            shadow(0.0, 1.0, 2.0, 0.0, rgb, lift),
            shadow(0.0, 6.0, 22.0, -2.0, rgb, lift),
        ],
        popover: vec![
            shadow(0.0, 1.0, 2.0, 0.0, rgb, lift),
            shadow(0.0, 8.0, 24.0, 0.0, rgb, lift),
        ],
        modal: vec![
            shadow(0.0, 2.0, 6.0, 0.0, rgb, lift),
            shadow(0.0, 18.0, 48.0, -4.0, rgb, lift),
        ],
    }
}

/// Parse a static theme literal (`#rrggbb` / `#rrggbbaa`). The literals below
/// are compile-time constants covered by `both_variants_build`, so a typo
/// fails the first test run rather than a user session.
#[expect(
    clippy::expect_used,
    reason = "static theme literals are compile-time constants, all exercised by `both_variants_build`"
)]
fn hex(value: &str) -> Hsla {
    parse_color(value).expect("static theme literal is a valid color")
}

impl Theme {
    /// The default light theme (Labonair Light).
    pub fn light() -> Self {
        Self {
            is_dark: false,
            core: CoreColors {
                background: hex("#f5f5f5"),
                foreground: hex("#333333"),
                card: hex("#f8f8f8"),
                card_foreground: hex("#333333"),
                popover: hex("#f8f8f8"),
                popover_foreground: hex("#333333"),
                primary: hex("#e6b450"),
                primary_foreground: hex("#333333"),
                secondary: hex("#e8e8e8"),
                secondary_foreground: hex("#333333"),
                muted: hex("#e8e8e8"),
                muted_foreground: hex("#8e8e8e"),
                accent: hex("#f0f0f0"),
                accent_foreground: hex("#333333"),
                destructive: hex("#e32d27"),
                destructive_foreground: hex("#ffffff"),
                border: hex("#e0e0e0"),
                input: hex("#e0e0e0"),
                ring: hex("#e6b450"),
                charts: [
                    hex("#e6b450"),
                    hex("#39bae6"),
                    hex("#5c7c1f"),
                    hex("#7b3ff2"),
                    hex("#d45113"),
                ],
            },
            sidebar: SidebarColors {
                background: hex("#f5f5f5"),
                foreground: hex("#333333"),
                primary: hex("#e6b450"),
                primary_foreground: hex("#333333"),
                accent: hex("#f0f0f0"),
                accent_foreground: hex("#333333"),
                border: hex("#e0e0e0"),
                ring: hex("#e6b450"),
            },
            surface: SurfaceColors {
                toolbar: hex("#f5f5f5"),
                title_bar: hex("#f5f5f5"),
                status_bar: hex("#f5f5f5"),
                hover_strong: hex("#e8e8e8"),
                sunken: hex("#e8e8e8"),
                action: hex("#333333"),
                action_foreground: hex("#f5f5f5"),
                action_hover: hex("#999999"),
                action_active: hex("#999999"),
            },
            float: FloatColors {
                canvas_top: hex("#f5f5f5"),
                canvas_mid: hex("#f5f5f5"),
                canvas_low: hex("#f5f5f5"),
                canvas_bottom: hex("#f5f5f5"),
                canvas_tint: transparent(),
                pane: hex("#f5f5f5"),
                pane_focused: hex("#f5f5f5"),
                pane_border: hex("#e0e0e0"),
                pane_border_focused: hex("#e6b450"),
                tab_active: hex("#ffffff"),
                hover: hex("#00000005"),
                pressed: hex("#e6b45026"),
            },
            border: BorderVariants {
                variant: hex("#e0e0e0"),
                focused: hex("#e6b450"),
                selected: hex("#e6b450"),
                transparent: transparent(),
                disabled: hex("#d8d8d8"),
                strong: hex("#e0e0e0"),
                subtle: hex("#e0e0e0"),
            },
            status: StatusColors {
                modified: hex("#39bae6"),
                error: hex("#e32d27"),
                warning: hex("#d68a38"),
                info: hex("#32a5cc"),
                hint: hex("#999999"),
                success: hex("#5c7c1f"),
            },
            diff: DiffColors {
                added_background: Some(hex("#aad94c23")),
                added_hollow_border: Some(hex("#aad94c60")),
                deleted_background: Some(hex("#f26d7823")),
                deleted_hollow_border: Some(hex("#f26d7860")),
                ..DiffColors::default()
            },
            interaction: InteractionColors {
                cursor: hex("#e6b450"),
                selection: hex("#e6b45020"),
            },
            terminal: TerminalPalette {
                background: hex("#ffffff"),
                foreground: hex("#333333"),
                bright_foreground: hex("#000000"),
                dim_foreground: hex("#666666"),
                normal: AnsiColors {
                    black: hex("#333333"),
                    red: hex("#e32d27"),
                    green: hex("#5c7c1f"),
                    yellow: hex("#d68a38"),
                    blue: hex("#39bae6"),
                    magenta: hex("#7b3ff2"),
                    cyan: hex("#0b8b8c"),
                    white: hex("#e8e8e8"),
                },
                bright: AnsiColors {
                    black: hex("#999999"),
                    red: hex("#ff8b8b"),
                    green: hex("#c5ff89"),
                    yellow: hex("#ffd966"),
                    blue: hex("#4daaff"),
                    magenta: hex("#e8b4ff"),
                    cyan: hex("#b8e6ff"),
                    white: hex("#ffffff"),
                },
                dim: AnsiColors {
                    black: hex("#666666"),
                    red: hex("#b82420"),
                    green: hex("#496118"),
                    yellow: hex("#aa6d2b"),
                    blue: hex("#2e95b8"),
                    magenta: hex("#6232c0"),
                    cyan: hex("#096f70"),
                    white: hex("#b8b8b8"),
                },
                cursor: hex("#e6b450"),
                selection: hex("#e6b45020"),
            },
            syntax: SyntaxColors {
                comment: Some(hex("#999999")),
                keyword: Some(hex("#d45113")),
                function: Some(hex("#d68a38")),
                macro_: Some(hex("#d45113")),
                type_: Some(hex("#0b5394")),
                constructor: Some(hex("#0b5394")),
                namespace: Some(hex("#0b5394")),
                string: Some(hex("#5c7c1f")),
                escape: Some(hex("#0b8b8c")),
                number: Some(hex("#7b3ff2")),
                boolean: Some(hex("#7b3ff2")),
                constant: Some(hex("#7b3ff2")),
                property: Some(hex("#d32852")),
                variable: Some(hex("#333333")),
                parameter: Some(hex("#333333")),
                operator: Some(hex("#d45113")),
                punctuation: Some(hex("#333333")),
                tag: Some(hex("#0b5394")),
                attribute: Some(hex("#d68a38")),
                label: Some(hex("#0b5394")),
            },
            editor: EditorColors {
                background: Some(hex("#ffffff")),
                foreground: Some(hex("#333333")),
                gutter_background: Some(hex("#ffffff")),
                line_number: Some(hex("#b0b0b0")),
                active_line_number: Some(hex("#666666")),
                active_line: Some(hex("#00000008")),
                indent_guide: Some(hex("#e0e0e0")),
                invisible: Some(hex("#cccccc")),
                selection_match: Some(hex("#e6b45020")),
                bracket_match: Some(hex("#00000000")),
                search_match: Some(hex("#e6b45040")),
                search_match_active: Some(hex("#e6b45080")),
                caret: Some(hex("#e6b450")),
            },
            scrollbar: ScrollbarColors {
                thumb: Some(hex("#e6b4501a")),
                thumb_hover: Some(hex("#e6b45033")),
            },
            radius: RadiusScale::ciel(),
            shadows: shadow_tiers(LIGHT_SHADOW, 0.07, 0.12),
            animation: Animation::default(),
        }
    }

    /// The default dark theme (Labonair Dark).
    pub fn dark() -> Self {
        Self {
            is_dark: true,
            core: CoreColors {
                background: hex("#181818"),
                foreground: hex("#bfbdb6"),
                card: hex("#222222"),
                card_foreground: hex("#bfbdb6"),
                popover: hex("#222222"),
                popover_foreground: hex("#bfbdb6"),
                primary: hex("#e6b450"),
                primary_foreground: hex("#181818"),
                secondary: hex("#313131"),
                secondary_foreground: hex("#bfbdb6"),
                muted: hex("#313131"),
                muted_foreground: hex("#9d9d9d"),
                accent: hex("#e6b4500d"),
                accent_foreground: hex("#bfbdb6"),
                destructive: hex("#f26d78"),
                destructive_foreground: hex("#181818"),
                border: hex("#2b2b2b"),
                input: hex("#2b2b2b"),
                ring: hex("#e6b450"),
                charts: [
                    hex("#e6b450"),
                    hex("#39bae6"),
                    hex("#aad94c"),
                    hex("#d2a6ff"),
                    hex("#ff8f40"),
                ],
            },
            sidebar: SidebarColors {
                background: hex("#181818"),
                foreground: hex("#bfbdb6"),
                primary: hex("#e6b450"),
                primary_foreground: hex("#181818"),
                accent: hex("#e6b4500d"),
                accent_foreground: hex("#bfbdb6"),
                border: hex("#2b2b2b"),
                ring: hex("#e6b450"),
            },
            surface: SurfaceColors {
                toolbar: hex("#181818"),
                title_bar: hex("#181818"),
                status_bar: hex("#181818"),
                hover_strong: hex("#313131"),
                sunken: hex("#2b2b2b"),
                action: hex("#bfbdb6"),
                action_foreground: hex("#181818"),
                action_hover: hex("#ffffff"),
                action_active: hex("#9d9d9d"),
            },
            float: FloatColors {
                canvas_top: hex("#181818"),
                canvas_mid: hex("#181818"),
                canvas_low: hex("#181818"),
                canvas_bottom: hex("#181818"),
                canvas_tint: transparent(),
                pane: hex("#181818"),
                pane_focused: hex("#181818"),
                pane_border: hex("#2b2b2b"),
                pane_border_focused: hex("#e6b450"),
                tab_active: hex("#2b2b2b"),
                hover: hex("#e6b4500d"),
                pressed: hex("#e6b45026"),
            },
            border: BorderVariants {
                variant: hex("#2b2b2b"),
                focused: hex("#e6b450"),
                selected: hex("#e6b450"),
                transparent: transparent(),
                disabled: hex("#3c3c3c"),
                strong: hex("#2b2b2b"),
                subtle: hex("#2b2b2b"),
            },
            status: StatusColors {
                modified: hex("#39bae6"),
                error: hex("#f26d78"),
                warning: hex("#e6b450"),
                info: hex("#39bae6"),
                hint: hex("#6c7380"),
                success: hex("#aad94c"),
            },
            diff: DiffColors {
                added_background: Some(hex("#aad94c15")),
                added_hollow_border: Some(hex("#aad94c40")),
                deleted_background: Some(hex("#f26d7815")),
                deleted_hollow_border: Some(hex("#f26d7840")),
                ..DiffColors::default()
            },
            interaction: InteractionColors {
                cursor: hex("#e6b450"),
                selection: hex("#e6b45020"),
            },
            terminal: TerminalPalette {
                background: hex("#181818"),
                foreground: hex("#cccccc"),
                bright_foreground: hex("#ffffff"),
                dim_foreground: hex("#9d9d9d"),
                normal: AnsiColors {
                    black: hex("#181818"),
                    red: hex("#f26d78"),
                    green: hex("#aad94c"),
                    yellow: hex("#e6b450"),
                    blue: hex("#39bae6"),
                    magenta: hex("#d2a6ff"),
                    cyan: hex("#95e6cb"),
                    white: hex("#bfbdb6"),
                },
                bright: AnsiColors {
                    black: hex("#6c7380"),
                    red: hex("#ff8b8b"),
                    green: hex("#c5ff89"),
                    yellow: hex("#ffd966"),
                    blue: hex("#4daaff"),
                    magenta: hex("#e8b4ff"),
                    cyan: hex("#b8e6ff"),
                    white: hex("#ffffff"),
                },
                dim: AnsiColors {
                    black: hex("#181818"),
                    red: hex("#c45560"),
                    green: hex("#88ac3c"),
                    yellow: hex("#b89040"),
                    blue: hex("#2e95b8"),
                    magenta: hex("#a885cc"),
                    cyan: hex("#77b8a2"),
                    white: hex("#999690"),
                },
                cursor: hex("#e6b450"),
                selection: hex("#e6b45020"),
            },
            syntax: SyntaxColors {
                comment: Some(hex("#6c7380")),
                keyword: Some(hex("#ff8f40")),
                function: Some(hex("#e6b450")),
                macro_: Some(hex("#ff8f40")),
                type_: Some(hex("#39bae6")),
                constructor: Some(hex("#39bae6")),
                namespace: Some(hex("#39bae6")),
                string: Some(hex("#aad94c")),
                escape: Some(hex("#95e6cb")),
                number: Some(hex("#d2a6ff")),
                boolean: Some(hex("#d2a6ff")),
                constant: Some(hex("#d2a6ff")),
                property: Some(hex("#f07178")),
                variable: Some(hex("#bfbdb6")),
                parameter: Some(hex("#bfbdb6")),
                operator: Some(hex("#ff8f40")),
                punctuation: Some(hex("#bfbdb6")),
                tag: Some(hex("#39bae6")),
                attribute: Some(hex("#e6b450")),
                label: Some(hex("#39bae6")),
            },
            editor: EditorColors {
                background: Some(hex("#1f1f1f")),
                foreground: Some(hex("#bfbdb6")),
                gutter_background: Some(hex("#1f1f1f")),
                line_number: Some(hex("#6e7681")),
                active_line_number: Some(hex("#bfbdb6")),
                active_line: Some(hex("#ffffff05")),
                indent_guide: Some(hex("#2b2b2b")),
                invisible: Some(hex("#3c3c3c")),
                selection_match: Some(hex("#e6b45015")),
                bracket_match: Some(hex("#00000000")),
                search_match: Some(hex("#e6b45033")),
                search_match_active: Some(hex("#e6b45066")),
                caret: Some(hex("#e6b450")),
            },
            scrollbar: ScrollbarColors {
                thumb: Some(hex("#e6b4501a")),
                thumb_hover: Some(hex("#e6b45033")),
            },
            radius: RadiusScale::ciel(),
            shadows: shadow_tiers(DARK_SHADOW, 0.25, 0.40),
            animation: Animation::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stacked_layers_composite_to_the_single_layer_opacity() {
        for material in [
            SurfaceMaterial::Opaque,
            SurfaceMaterial::Glassy(30),
            SurfaceMaterial::Glassy(80),
            SurfaceMaterial::ImageGlassy(30),
            SurfaceMaterial::ImageClassic,
        ] {
            for layer in [VibrancyLayer::Canvas, VibrancyLayer::Sidebar] {
                let a = layer.stacked_opacity_in(material);
                let total = 1.0 - (1.0 - a) * (1.0 - a);
                assert!(
                    (total - layer.opacity_in(material)).abs() < 1e-5,
                    "{layer:?}"
                );
                assert!(a <= layer.opacity_in(material) + 1e-6);
            }
        }
        // Opaque stays opaque and returns the colour untouched.
        let c = gpui::hsla(0.5, 0.5, 0.5, 1.0);
        assert_eq!(
            VibrancyLayer::Canvas.resolve_stacked(c, SurfaceMaterial::Opaque),
            c
        );
        assert!(
            VibrancyLayer::Canvas
                .resolve_stacked(c, SurfaceMaterial::Glassy(GLASS_TRANSPARENCY_DEFAULT))
                .a
                < 1.0
        );
    }

    use crate::color::{oklch_a, to_rgb8};

    fn close(a: [u8; 3], b: [u8; 3], tol: i32) -> bool {
        a.iter()
            .zip(b.iter())
            .all(|(x, y)| (*x as i32 - *y as i32).abs() <= tol)
    }

    #[test]
    fn vibrancy_layers_keep_a_clear_material_hierarchy() {
        assert!(VibrancyLayer::Toolbar.opacity() < VibrancyLayer::Canvas.opacity());
        assert!(VibrancyLayer::Sidebar.opacity() < VibrancyLayer::Card.opacity());
        assert!(VibrancyLayer::Card.opacity() < VibrancyLayer::Popover.opacity());
        assert_eq!(VibrancyLayer::Divider.opacity(), 0.56);

        let base = oklch_a(55.0, 0.03, 250.0, 0.5);
        let material =
            VibrancyLayer::Card.resolve(base, SurfaceMaterial::Glassy(GLASS_TRANSPARENCY_DEFAULT));
        assert_eq!(
            VibrancyLayer::Card.resolve(base, SurfaceMaterial::Opaque),
            base
        );
        assert_eq!(
            (material.h, material.s, material.l),
            (base.h, base.s, base.l)
        );
        assert!((material.a - base.a * VibrancyLayer::Card.opacity()).abs() < 1e-6);
    }

    #[test]
    fn glass_transparency_scales_surfaces() {
        let at = |g| VibrancyLayer::Toolbar.opacity_in(SurfaceMaterial::Glassy(g));
        assert_eq!(at(0), 1.0);
        assert!((at(GLASS_TRANSPARENCY_DEFAULT) - VibrancyLayer::Toolbar.opacity()).abs() < 1e-6);
        assert!(at(100) < at(GLASS_TRANSPARENCY_DEFAULT) && at(100) >= 0.2);
        assert_eq!(
            VibrancyLayer::Divider.opacity_in(SurfaceMaterial::Glassy(100)),
            VibrancyLayer::Divider.opacity()
        );
    }

    #[test]
    fn background_image_makes_large_surfaces_more_transparent() {
        use SurfaceMaterial::*;
        for layer in [
            VibrancyLayer::Canvas,
            VibrancyLayer::Toolbar,
            VibrancyLayer::Sidebar,
            VibrancyLayer::Terminal,
        ] {
            assert!(
                layer.opacity_in(ImageClassic)
                    < layer.opacity_in(Glassy(GLASS_TRANSPARENCY_DEFAULT))
            );
            assert!(
                layer.opacity_in(ImageGlassy(GLASS_TRANSPARENCY_DEFAULT))
                    < layer.opacity_in(ImageClassic)
            );
            assert!(layer.opacity_in(ImageClassic) < 1.0);
        }
        assert_eq!(VibrancyLayer::Canvas.opacity_in(ImageClassic), 0.78);
        // Floating layers stay readable on any image.
        assert!(VibrancyLayer::Popover.opacity_in(ImageGlassy(GLASS_TRANSPARENCY_DEFAULT)) >= 0.9);
        let base = oklch_a(55.0, 0.03, 250.0, 1.0);
        assert_eq!(VibrancyLayer::Canvas.resolve(base, Opaque), base);
        assert_eq!(
            VibrancyLayer::Canvas
                .resolve(base, SurfaceMaterial::Glassy(GLASS_TRANSPARENCY_DEFAULT))
                .a,
            VibrancyLayer::Canvas.opacity()
        );
        assert!(SurfaceMaterial::new(false, true, 30).has_image());
        assert!(!SurfaceMaterial::new(true, false, 30).has_image());
    }

    #[test]
    fn ciel_theme_defaults_use_the_ciel_radius_scale_and_soft_dark_shadows() {
        for theme in [Theme::light(), Theme::dark()] {
            assert_eq!(theme.radius, RadiusScale::ciel());
            // Every tier is a contact layer plus an ambient layer.
            for tier in [
                &theme.shadows.row,
                &theme.shadows.pane,
                &theme.shadows.pane_focused,
                &theme.shadows.popover,
                &theme.shadows.modal,
            ] {
                assert_eq!(tier.len(), 2);
            }
            // A focused card casts a stronger shadow than a resting one.
            assert!(theme.shadows.pane_focused[1].color.a > theme.shadows.pane[1].color.a);
        }

        let dark = Theme::dark();
        assert!(dark.shadows.row[0].color.a < 0.3);
        assert!(dark.shadows.popover[0].color.a <= 0.4);
    }

    #[test]
    fn float_layer_defaults_are_a_flat_canvas_with_translucent_state() {
        for theme in [Theme::light(), Theme::dark()] {
            let f = theme.float;
            assert_eq!(f.canvas_top, f.canvas_bottom, "the canvas is flat");
            assert!(f.hover.a < 1.0 && f.pressed.a > f.hover.a);
            assert!(f.pane.a == 1.0, "cards are opaque so editor bodies match");
        }
    }

    #[test]
    fn shadow_stack_keeps_at_most_three_layers() {
        let s = Theme::light().shadows;
        let four = vec![s.pane[0]; 4];
        assert_eq!(ShadowStack::from_layers(&four).to_box_shadows().len(), 3);
        assert_eq!(ShadowStack::from_layers(&s.pane).to_box_shadows().len(), 2);
        assert!(ShadowStack::from_layers(&[]).to_box_shadows().is_empty());
    }

    #[test]
    fn both_variants_build() {
        let _ = Theme::light();
        let _ = Theme::dark();
    }

    #[test]
    fn dark_spot_checks_against_the_labonair_palette() {
        let d = Theme::dark();
        assert!(close(to_rgb8(d.core.primary), [0xE6, 0xB4, 0x50], 1));
        assert!(close(to_rgb8(d.core.background), [0x18, 0x18, 0x18], 1));
        assert!(close(to_rgb8(d.surface.toolbar), [0x18, 0x18, 0x18], 1));
        assert!(close(to_rgb8(d.surface.sunken), [0x2B, 0x2B, 0x2B], 1));
        assert!(close(
            to_rgb8(d.editor_surface().background),
            [0x1F, 0x1F, 0x1F],
            1
        ));
        assert!(close(
            to_rgb8(d.syntax_palette().keyword),
            [0xFF, 0x8F, 0x40],
            1
        ));
    }

    #[test]
    fn light_spot_checks_against_the_labonair_palette() {
        let l = Theme::light();
        assert!(close(to_rgb8(l.core.primary), [0xE6, 0xB4, 0x50], 1));
        assert!(close(to_rgb8(l.core.background), [0xF5, 0xF5, 0xF5], 1));
        assert!(close(to_rgb8(l.surface.sunken), [0xE8, 0xE8, 0xE8], 1));
        assert!(close(
            to_rgb8(l.editor_surface().background),
            [0xFF, 0xFF, 0xFF],
            1
        ));
        assert!(close(
            to_rgb8(l.syntax_palette().keyword),
            [0xD4, 0x51, 0x13],
            1
        ));
    }

    #[test]
    fn selection_carries_alpha() {
        let alpha = f32::from(0x20_u8) / 255.0;
        assert!((Theme::dark().interaction.selection.a - alpha).abs() < 0.01);
        assert!((Theme::light().interaction.selection.a - alpha).abs() < 0.01);
    }

    #[test]
    fn radius_scale_is_the_ciel_scale() {
        let r = Theme::light().radius;
        assert_eq!((r.sm, r.md, r.lg, r.xl), (4.0, 8.0, 12.0, 14.0));
        assert_eq!((r.xl2, r.xl3, r.xl4), (20.0, 22.0, 30.0));
        assert_eq!(r.window, 12.0);
        assert_eq!(r.scaled(2.0).md, 16.0);
        assert_eq!(r.scaled(2.0).window, 12.0);
    }

    #[test]
    fn shadow_layer_counts() {
        let s = Theme::dark().shadows;
        assert_eq!(s.row.len(), 2);
        assert_eq!(s.popover.len(), 2);
        assert!((s.popover[0].color.a - 0.40).abs() < 1e-6);
        assert!((s.pane[1].color.a - 0.25).abs() < 1e-6);
        assert_eq!(s.pane[1].spread, -2.0);
    }

    #[test]
    fn animation_durations() {
        let a = Theme::light().animation;
        assert_eq!(a.dur_fast, Duration::from_millis(120));
        assert_eq!(a.dur_base, Duration::from_millis(160));
        assert_eq!(a.dur_slow, Duration::from_millis(200));
    }

    #[test]
    fn cubic_bezier_eval_endpoints_and_monotonic() {
        let e = Theme::dark().animation.ease_premium;
        assert!(e.eval(0.0).abs() < 1e-4, "starts at 0");
        assert!((e.eval(1.0) - 1.0).abs() < 1e-4, "ends at 1");
        // `--ease-premium` (0.16, 1, 0.3, 1) is an "ease-out expo" curve: it
        // races ahead of linear early on.
        assert!(e.eval(0.25) > 0.25);
        assert!(e.eval(0.5) > 0.5);
        // Non-decreasing over the domain.
        let mut prev = -1.0;
        for i in 0..=20 {
            let y = e.eval(i as f32 / 20.0);
            assert!(y + 1e-4 >= prev, "monotonic at t={}", i);
            prev = y;
        }
        // Linear identity curve round-trips.
        let lin = CubicBezier {
            x1: 0.0,
            y1: 0.0,
            x2: 1.0,
            y2: 1.0,
        };
        assert!((lin.eval(0.4) - 0.4).abs() < 1e-3);
    }

    #[test]
    fn tab_in_from_scale_matches_reference_keyframe() {
        // `@keyframes labonair-tab-in { from { transform: scale(0.86) } }`
        assert!((TAB_IN_FROM_SCALE - 0.86).abs() < 1e-6);
    }

    use crate::contrast::contrast_ratio as contrast;

    #[test]
    fn body_text_meets_wcag_aa_contrast() {
        // Primary UI + terminal text on their own backgrounds must clear the
        // 4.5:1 AA threshold in both variants — a regression guard so a token
        // edit can't silently make text unreadable.
        for t in [Theme::light(), Theme::dark()] {
            assert!(
                contrast(t.core.foreground, t.core.background) >= 4.5,
                "fg/bg contrast too low ({}): {:.2}",
                if t.is_dark { "dark" } else { "light" },
                contrast(t.core.foreground, t.core.background)
            );
            assert!(
                contrast(t.terminal.foreground, t.terminal.background) >= 4.5,
                "terminal fg/bg contrast too low ({}): {:.2}",
                if t.is_dark { "dark" } else { "light" },
                contrast(t.terminal.foreground, t.terminal.background)
            );
            // Muted/secondary text is allowed to be dimmer but must stay legible
            // (WCAG AA large-text / UI-component threshold of 3:1).
            assert!(
                contrast(t.core.muted_foreground, t.core.background) >= 3.0,
                "muted-fg contrast too low ({}): {:.2}",
                if t.is_dark { "dark" } else { "light" },
                contrast(t.core.muted_foreground, t.core.background)
            );
        }
    }

    #[test]
    fn terminal_palette_is_fully_populated() {
        // Compile-time guarantee of 8+8+8; here assert the groups differ so we
        // know no row was left as a copy/paste of another.
        let t = Theme::dark().terminal;
        assert_ne!(t.normal.red, t.bright.red);
        assert_ne!(t.normal.red, t.dim.red);
        assert_ne!(t.background, t.foreground);
    }
}
