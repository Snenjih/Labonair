// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Labonair theme system.
//!
//! The design *tokens* (`Theme`, `RadiusScale`, `ThemeMetrics`, `ActiveTheme`,
//! colour structs, `IconThemeContent`, the `UiTheme` contrast/contract) live
//! in the foundation-level [`labonair_theme_tokens`] crate and are re-exported
//! here for compatibility. This crate owns the *runtime*: the `ThemeStore`
//! entity, the built-in colour/icon registries, preview/activation, fonts, and
//! user theme files.

mod bundled;
pub mod command_ids;
pub mod command_provider;
pub mod fonts;
pub mod icon_theme;
mod import;
mod prefs;
pub mod registry;
pub mod store;
mod ui_theme_impl;

pub use labonair_theme_tokens::tokens::EditorSurface;
pub use labonair_theme_tokens::{
    composite_over, contrast_ratio, oklch, oklch_a, parse_color, relative_luminance, to_hex,
    to_rgb8, transparent, ActiveTheme, ActiveThemeExt, Animation, AnimationLevel, AnsiColors,
    BorderVariants, ChevronIcons, CoreColors, CubicBezier, DiffColors, DiffSideColors,
    DirectoryIcons, FloatColors, GlobalActiveTheme, IconDefinition, IconThemeContent,
    InteractionColors, PaneHighlight, PaneLayout, RadiusScale, ShadowLayer, ShadowStack, Shadows,
    SidebarColors, StatusColors, SurfaceColors, TerminalPalette, Theme, ThemeMetrics, UiDensity,
    UiTheme, VibrancyLayer, BUILTIN_ICON_THEME_ID, BUILTIN_ICON_THEME_NAME, TAB_IN_FROM_SCALE,
};
pub use labonair_theme_tokens::{
    parse_family_stack, FontInput, FontLimits, FontRole, FontSpec, Typography, TypographyInput,
    MONO_FONT_FAMILY, UI_FONT_FAMILY, WEIGHT_RANGE,
};

/// The `contrast` module path is kept for callers that used
/// `labonair_theme::contrast::…`.
pub mod contrast {
    pub use labonair_theme_tokens::contrast::*;
}

pub use fonts::{
    embedded_fonts, font_catalog, refresh_font_catalog, FontCatalog, GlobalFontCatalog,
};
pub use icon_theme::{
    IconThemeMeta, IconThemeNotFoundError, IconThemeRegistry, MATERIAL_ICON_THEME_ID,
};
pub use import::{ThemeFile, ThemeFileVariant, COLOR_TOKENS};
pub use prefs::{EditorThemeId, ThemePreference};
pub use registry::{
    Appearance, ShadowSpec, ThemeFamilyContent, ThemeMeta, ThemeNotFoundError, ThemeRegistry,
    ThemeVariantContent, BUILTIN_FAMILY, SHADOW_TIERS,
};
pub use store::{
    active_theme, init as init_theme, init_fonts, menu_metrics, modal_scrim, theme_store,
    DiffHunkColors, DiffHunkSide, DiffSurface, GlobalTheme, ThemeMode, ThemeStore, SCROLLBAR_SIZE,
};
