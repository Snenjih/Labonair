// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Runtime theme provider and store.
//!
//! [`ThemeStore`] is a GPUI entity and the single source of truth for which
//! [`Theme`] is currently active. It holds the user's [`ThemePreference`]
//! (System / Light / Dark), the [`ThemeMode`] resolved from the system
//! appearance, the default light/dark themes (built once from the design tokens
//! in `labonair-theme`), and an optional imported custom theme.
//!
//! Access from UI components goes through the [`GlobalTheme`] global — see
//! [`active_theme`] / [`theme_store`]. Components must never hold their own
//! theme state.

use std::path::Path;

use crate::registry::Appearance;
use crate::{
    Animation, IconThemeContent, IconThemeMeta, IconThemeRegistry, RadiusScale, Shadows, Theme,
    ThemeMeta, ThemeRegistry,
};
use gpui::{App, AppContext, Context, Entity, Font, Global, Hsla, WindowAppearance};
use labonair_theme_tokens::{
    ActiveTheme, FontRole, FontSpec, GlobalActiveTheme, SurfaceMaterial, ThemeMetrics,
    VibrancyLayer,
};

/// Re-exported from the crate root so the command-palette and settings crates can name
/// them without depending on the UI crates.
pub use crate::{EditorThemeId, ThemePreference};

// The `impl labonair_theme_tokens::UiTheme for ThemeStore` lives in
// `crate::ui_theme_impl`: the `UiTheme` contract moved to the
// foundation `labonair-theme-tokens` leaf, so this crate can own the impl.

/// The concrete appearance mode after resolving [`ThemePreference::System`]
/// against the current system appearance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemeMode {
    Light,
    #[default]
    Dark,
}

impl ThemeMode {
    /// Maps a GPUI [`WindowAppearance`] onto a light/dark mode.
    pub fn from_appearance(appearance: WindowAppearance) -> Self {
        match appearance {
            WindowAppearance::Light | WindowAppearance::VibrantLight => ThemeMode::Light,
            WindowAppearance::Dark | WindowAppearance::VibrantDark => ThemeMode::Dark,
        }
    }
}

/// Colors for one side (added or deleted) of a diff hunk.
#[derive(Debug, Clone, Copy)]
pub struct DiffHunkSide {
    /// Filled row background.
    pub background: Hsla,
    /// Faint row background of a hollow (outlined) hunk.
    pub hollow_background: Hsla,
    /// 1px outline of a hollow hunk.
    pub hollow_border: Hsla,
    /// Word-level change highlight.
    pub word: Hsla,
    /// Gutter marker bar.
    pub marker: Hsla,
}

/// Added / deleted hunk colors, see [`ThemeStore::diff_hunk_colors`].
#[derive(Debug, Clone, Copy)]
pub struct DiffHunkColors {
    pub added: DiffHunkSide,
    pub deleted: DiffHunkSide,
}

/// Layered surfaces of a diff view. Built from the foreground over the opaque
/// background so a dark and a light theme get the same depth: code area <
/// gutter < excerpt separator < file header.
#[derive(Debug, Clone, Copy)]
pub struct DiffSurface {
    /// Code area. Always opaque, also with translucent surfaces on.
    pub code: Hsla,
    pub gutter: Hsla,
    pub gutter_border: Hsla,
    /// Band between two excerpts of a file.
    pub separator: Hsla,
    pub separator_border: Hsla,
    pub header: Hsla,
    pub header_hover: Hsla,
    pub header_border: Hsla,
    pub line_number: Hsla,
    pub line_number_changed: Hsla,
    /// Missing side of a split row (hatch lines).
    pub filler: Hsla,
}

/// Central theme state. Created once at startup and stored as a GPUI entity;
/// exposed app-wide via [`GlobalTheme`].
pub struct ThemeStore {
    preference: ThemePreference,
    /// Light/dark as reported by the system, regardless of `preference`.
    system_mode: ThemeMode,
    /// Default themes, built once from the design tokens — never recomputed.
    light: Theme,
    dark: Theme,
    /// A resolved registry or directly set theme; overrides the default theme.
    custom: Option<Theme>,
    /// `custom` before the runtime font overrides are applied — the source the
    /// overridden `custom` is rebuilt from when the overrides change.
    custom_base: Option<Theme>,
    /// A transient live preview (command-palette theme hover) — overrides
    /// everything while set, never persisted. Cleared by `cancel_preview`.
    preview: Option<Theme>,
    /// The editor syntax-highlighting colour scheme.
    editor_theme: EditorThemeId,
    /// The theme family/variant registry: the embedded built-in
    /// catalog. File loading remains an extension adapter and is not invoked
    /// by the current product workflow.
    registry: ThemeRegistry,
    /// The active registry family name (`None` = the built-in light/dark). When
    /// set it is resolved through [`ThemeRegistry::resolve_family_variant`] into
    /// `custom` on every mode / appearance / registry change.
    active_family: Option<String>,
    /// The id last passed to [`Self::set_active_theme`] (`"default"` = built-in),
    /// so an unchanged re-selection is a no-op.
    selected_theme_id: String,
    /// The theme ids chosen for light and dark mode. The one matching the
    /// resolved mode is the active theme.
    mode_themes: (String, String),
    /// Per-mode variant override for `active_family` (e.g. Catppuccin "Mocha").
    registry_variant: Option<String>,
    /// User theme files skipped by the last [`Self::reload_user_themes`], kept
    /// so Settings can list them next to the theme grid.
    rejected_themes: Vec<crate::registry::RejectedTheme>,
    /// The icon-theme registry: the embedded built-in catalog. File
    /// loading remains an extension adapter and is not invoked by the current
    /// product workflow.
    icon_registry: IconThemeRegistry,
    /// Active icon-theme id (`"default"` = the built-in "Labonair" set). Resolved
    /// through [`IconThemeRegistry::get`] on every access by [`Self::icon_theme`].
    active_icon_theme: String,
    /// Transient icon-theme preview used by the command palette. It is never
    /// persisted and is discarded when the palette closes or changes page.
    preview_icon_theme: Option<String>,
    /// The live metric layer: font scales, UI density, corner-radius
    /// scale, reduce-motion. Pushed in by the settings bridge via
    /// [`Self::set_metrics`]; `ThemeMetrics::default()` reproduces the unscaled
    /// rendering.
    metrics: ThemeMetrics,
    /// Cached colour+metric combination — rebuilt by [`Self::rebuild_active`] on
    /// every colour or metric change, never per frame. Mirrored into
    /// [`GlobalActiveTheme`] by the observer in [`init`].
    active: ActiveTheme,
}

impl ThemeStore {
    /// Builds the store from the initial system appearance.
    pub fn new(appearance: WindowAppearance) -> Self {
        let mut store = Self {
            preference: ThemePreference::default(),
            system_mode: ThemeMode::from_appearance(appearance),
            light: Theme::light(),
            dark: Theme::dark(),
            custom: None,
            custom_base: None,
            preview: None,
            editor_theme: EditorThemeId::default(),
            registry: ThemeRegistry::builtin(),
            active_family: None,
            selected_theme_id: "default".to_string(),
            mode_themes: ("default".to_string(), "default".to_string()),
            registry_variant: None,
            rejected_themes: Vec::new(),
            icon_registry: IconThemeRegistry::builtin(),
            active_icon_theme: crate::BUILTIN_ICON_THEME_ID.to_string(),
            preview_icon_theme: None,
            metrics: ThemeMetrics::default(),
            active: ActiveTheme::new(Theme::dark(), ThemeMetrics::default()),
        };
        store.rebuild_active();
        store
    }

    /// The live metric layer.
    pub fn metrics(&self) -> &ThemeMetrics {
        &self.metrics
    }

    /// The cached colour+metric [`ActiveTheme`] — what UI code renders from.
    pub fn active_theme(&self) -> &ActiveTheme {
        &self.active
    }

    /// Replace the metric layer (settings → live). Rebuilds [`Self::active`]
    /// and re-renders only on a real change.
    pub fn set_metrics(&mut self, mut metrics: ThemeMetrics, cx: &mut Context<Self>) {
        // `background_active` is pushed by the background owner, not derived
        // from settings: a settings re-apply must not reset it.
        metrics.background_active = self.metrics.background_active;
        if self.metrics == metrics {
            return;
        }
        self.metrics = metrics;
        self.rebuild_active();
        cx.notify();
    }

    /// Whether a background image is currently shown in the window. Surfaces
    /// then resolve translucent (see [`VibrancyLayer::resolve`]) so the image
    /// stays visible. Pushed by the shell from the background owner.
    pub fn set_background_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.metrics.background_active == active {
            return;
        }
        self.metrics.background_active = active;
        self.rebuild_active();
        cx.notify();
    }

    /// Recompute [`Self::active`] from the currently-resolved [`Theme`] and the
    /// live [`ThemeMetrics`]. Cheap; call after any colour or metric change.
    fn rebuild_active(&mut self) {
        let _span =
            tracing::trace_span!(target: "labonair::perf", "active_theme_recompute").entered();
        let theme = self.theme().clone();
        self.active = ActiveTheme::new(theme, self.metrics.clone());
    }

    /// The icon-theme registry.
    pub fn icon_registry(&self) -> &IconThemeRegistry {
        &self.icon_registry
    }

    /// Every selectable icon theme (built-in first).
    pub fn list_icon_themes(&self) -> Vec<IconThemeMeta> {
        self.icon_registry.list()
    }

    /// The active icon-theme id (`"default"` for the built-in set). Persisted to
    /// `appearance.icon_theme`.
    pub fn active_icon_theme_id(&self) -> &str {
        &self.active_icon_theme
    }

    /// The resolved active icon theme — falls back to the built-in set if the
    /// stored id no longer names a registered theme.
    pub fn icon_theme(&self) -> &IconThemeContent {
        let id = self
            .preview_icon_theme
            .as_deref()
            .unwrap_or(&self.active_icon_theme);
        self.icon_registry
            .get(id)
            .unwrap_or_else(|_| self.icon_registry.builtin_theme())
    }

    /// Activate an icon theme by id (`""` / `"default"` = built-in). The caller
    /// persists the id to `appearance.icon_theme`.
    pub fn set_active_icon_theme(
        &mut self,
        id: impl Into<String>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let id = id.into();
        let id = if id.is_empty() {
            crate::BUILTIN_ICON_THEME_ID.to_string()
        } else {
            id
        };
        if !self.icon_registry.contains(&id) {
            return Err(format!("icon theme not found: {id}"));
        }
        let had_preview = self.preview_icon_theme.take().is_some();
        if self.active_icon_theme != id {
            self.active_icon_theme = id;
            cx.notify();
        } else if had_preview {
            cx.notify();
        }
        Ok(())
    }

    /// Preview a registered icon theme without changing the persisted active
    /// selection. `None` restores the active theme.
    pub fn preview_icon_theme(
        &mut self,
        id: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let next = match id {
            None => None,
            Some(id) if self.icon_registry.contains(id) => Some(id.to_string()),
            Some(id) => return Err(format!("icon theme not found: {id}")),
        };
        if self.preview_icon_theme != next {
            self.preview_icon_theme = next;
            cx.notify();
        }
        Ok(())
    }

    /// Cancel a transient icon-theme preview and restore the active theme.
    pub fn cancel_icon_theme_preview(&mut self, cx: &mut Context<Self>) {
        if self.preview_icon_theme.take().is_some() {
            cx.notify();
        }
    }

    /// The theme family/variant registry.
    pub fn registry(&self) -> &ThemeRegistry {
        &self.registry
    }

    /// Every selectable theme variant (built-in family first).
    pub fn list_themes(&self) -> Vec<ThemeMeta> {
        self.registry.list()
    }

    /// The active registry theme id (`"Family/Variant"`), or `"default"` for the
    /// built-in light/dark themes. This is what persists to `appearance.app_theme`.
    pub fn active_theme_id(&self) -> String {
        match (&self.active_family, &self.registry_variant) {
            (Some(fam), Some(var)) => format!("{fam}/{var}"),
            (Some(fam), None) => fam.clone(),
            (None, _) => "default".to_string(),
        }
    }

    fn appearance(&self) -> Appearance {
        match self.mode() {
            ThemeMode::Dark => Appearance::Dark,
            ThemeMode::Light => Appearance::Light,
        }
    }

    /// Activate a registry theme by id (`"Family/Variant"`, a bare family name,
    /// or a flat variant name). `"default"` / `""` reverts to the built-in
    /// light/dark themes. The caller is responsible for persisting the id to `appearance.app_theme`.
    pub fn set_active_theme(
        &mut self,
        id: impl Into<String>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let id = id.into();
        let id = if id.is_empty() {
            "default".to_string()
        } else {
            id
        };
        // One theme for every mode; per-mode choices go through
        // [`Self::set_mode_themes`].
        self.mode_themes = (id.clone(), id.clone());
        // The settings bridge re-applies on every settings write; an unchanged
        // selection must not re-resolve the theme, drop a live preview or
        // re-render.
        if id == self.selected_theme_id {
            return Ok(());
        }
        if id == "default" {
            self.selected_theme_id = id;
            self.active_family = None;
            self.registry_variant = None;
            self.custom_base = None;
            self.rebuild_custom();
            cx.notify();
            return Ok(());
        }
        let family = self
            .registry
            .family_of(&id)
            .ok_or_else(|| format!("theme not found: {id}"))?;
        // A flat "Family/Variant" id also seeds the variant override.
        let variant = id
            .split_once('/')
            .map(|(_, v)| v.to_string())
            .filter(|v| !v.is_empty());
        self.selected_theme_id = id;
        self.active_family = Some(family);
        self.registry_variant = variant;
        self.reresolve_custom();
        cx.notify();
        Ok(())
    }

    /// Choose the theme for light and dark mode; the one for the resolved mode
    /// becomes active now and again whenever the mode changes.
    pub fn set_mode_themes(
        &mut self,
        light: impl Into<String>,
        dark: impl Into<String>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let themes = (light.into(), dark.into());
        let result = self.apply_mode_theme_of(&themes, cx);
        self.mode_themes = themes;
        result
    }

    /// The theme ids chosen for `(light, dark)` mode.
    pub fn mode_themes(&self) -> (&str, &str) {
        (&self.mode_themes.0, &self.mode_themes.1)
    }

    fn apply_mode_theme(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let themes = self.mode_themes.clone();
        self.apply_mode_theme_of(&themes, cx)
    }

    fn apply_mode_theme_of(
        &mut self,
        themes: &(String, String),
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let id = match self.mode() {
            ThemeMode::Light => themes.0.clone(),
            ThemeMode::Dark => themes.1.clone(),
        };
        let result = self.set_active_theme(id, cx);
        self.mode_themes = themes.clone();
        result
    }

    /// Select a named variant of the active registry family (per-mode override).
    pub fn set_registry_variant(&mut self, name: Option<String>, cx: &mut Context<Self>) {
        if self.active_family.is_none() || self.registry_variant == name {
            return;
        }
        self.registry_variant = name;
        self.reresolve_custom();
        cx.notify();
    }

    /// The active registry family's variant override, if any.
    pub fn registry_variant(&self) -> Option<&str> {
        self.registry_variant.as_deref()
    }

    /// Rescan the user themes directory and rebuild the registry. If the active
    /// family survived the rescan it is re-resolved live; if it vanished the
    /// store falls back to the built-in themes. Returns the rejected files
    /// (unreadable, malformed, or missing a light/dark variant) so the caller
    /// can raise one notification per file.
    ///
    /// Deferred boundary: retained under test, not wired to any UI.
    pub fn reload_user_themes(
        &mut self,
        dir: &Path,
        cx: &mut Context<Self>,
    ) -> Vec<crate::registry::RejectedTheme> {
        let rejected = self.registry.load_user_themes(dir);
        self.finish_user_theme_reload(rejected.clone(), cx);
        rejected
    }

    pub fn replace_user_themes(
        &mut self,
        registry: ThemeRegistry,
        rejected: Vec<crate::registry::RejectedTheme>,
        cx: &mut Context<Self>,
    ) {
        self.registry = registry;
        self.finish_user_theme_reload(rejected, cx);
    }

    fn finish_user_theme_reload(
        &mut self,
        rejected: Vec<crate::registry::RejectedTheme>,
        cx: &mut Context<Self>,
    ) {
        self.rejected_themes = rejected.clone();
        if let Some(fam) = self.active_family.clone() {
            if !self.registry.contains(&fam) {
                self.active_family = None;
                self.registry_variant = None;
                self.custom_base = None;
            }
        }
        self.reresolve_custom();
        cx.notify();
    }

    /// User theme files skipped by the last reload (unreadable, malformed, or
    /// missing a light or dark variant).
    pub fn rejected_themes(&self) -> &[crate::registry::RejectedTheme] {
        &self.rejected_themes
    }

    /// The active editor syntax colour scheme.
    pub fn editor_theme(&self) -> EditorThemeId {
        self.editor_theme
    }

    /// Sets the editor syntax colour scheme. Re-renders only if it changed.
    pub fn set_editor_theme(&mut self, id: EditorThemeId, cx: &mut Context<Self>) {
        if self.editor_theme == id {
            return;
        }
        self.editor_theme = id;
        cx.notify();
    }

    /// Re-resolves the active registry theme (if any) against the current mode.
    fn reresolve_custom(&mut self) {
        self.preview = None;
        if let Some(fam) = self.active_family.clone() {
            let appearance = self.appearance();
            match self.registry.resolve_family_variant(
                &fam,
                appearance,
                self.registry_variant.as_deref(),
            ) {
                Ok((theme, _warnings)) => self.custom_base = Some(theme),
                Err(_) => {
                    self.active_family = None;
                    self.registry_variant = None;
                    self.custom_base = None;
                }
            }
        }
        self.rebuild_custom();
    }

    /// Rebuilds `custom` from `custom_base`.
    fn rebuild_custom(&mut self) {
        self.custom = self.custom_base.clone();
        self.rebuild_active();
    }

    /// The mode after applying the preference (System falls back to the
    /// system appearance).
    pub fn mode(&self) -> ThemeMode {
        match self.preference {
            ThemePreference::System => self.system_mode,
            ThemePreference::Light => ThemeMode::Light,
            ThemePreference::Dark => ThemeMode::Dark,
        }
    }

    pub fn preference(&self) -> ThemePreference {
        self.preference
    }

    /// Whether a custom user theme is currently active.
    pub fn has_custom_theme(&self) -> bool {
        self.custom.is_some()
    }

    /// The active theme: a live hover-preview if one is set (command palette),
    /// else the custom theme if one is set, otherwise the default theme for
    /// the resolved mode. Cheap — no allocation.
    pub fn theme(&self) -> &Theme {
        if let Some(preview) = &self.preview {
            return preview;
        }
        if let Some(custom) = &self.custom {
            return custom;
        }
        match self.mode() {
            ThemeMode::Light => &self.light,
            ThemeMode::Dark => &self.dark,
        }
    }

    /// Sets the user preference. Triggers a re-render only if it changed.
    pub fn set_preference(&mut self, preference: ThemePreference, cx: &mut Context<Self>) {
        if self.preference == preference {
            return;
        }
        self.preference = preference;
        let _ = self.apply_mode_theme(cx);
        self.reresolve_custom();
        cx.notify();
    }

    /// Called when GPUI reports a system appearance change. Only re-renders if
    /// the resolved active theme actually changes (i.e. preference is System).
    pub fn set_system_appearance(&mut self, appearance: WindowAppearance, cx: &mut Context<Self>) {
        let mode = ThemeMode::from_appearance(appearance);
        if self.system_mode == mode {
            return;
        }
        let was_following = self.preference == ThemePreference::System;
        self.system_mode = mode;
        if was_following {
            let _ = self.apply_mode_theme(cx);
            self.reresolve_custom();
            cx.notify();
        }
    }

    /// Directly sets a resolved custom theme (`Some`) or clears it (`None`).
    pub fn set_custom_theme(&mut self, theme: Option<Theme>, cx: &mut Context<Self>) {
        if self.custom_base == theme {
            return;
        }
        self.custom_base = theme;
        self.active_family = None;
        self.registry_variant = None;
        self.rebuild_custom();
        cx.notify();
    }

    /// Live-preview a registry theme by id (`"family/Variant"`, a family
    /// name/id, or a flat variant name); `""` / `"default"` previews the
    /// built-in default for the resolved mode. No persistence — command-palette
    /// hover. Silently ignores an unknown id.
    pub fn preview_registry_theme(&mut self, id: &str, cx: &mut Context<Self>) {
        let theme = if id.is_empty() || id == "default" {
            match self.mode() {
                ThemeMode::Dark => Theme::dark(),
                ThemeMode::Light => Theme::light(),
            }
        } else {
            match self.registry.resolve(id, self.appearance()) {
                Ok((theme, _)) => theme,
                Err(_) => return,
            }
        };
        self.preview = Some(theme);
        self.rebuild_active();
        cx.notify();
    }

    /// Drop any live preview, reverting to the persisted active theme.
    pub fn cancel_preview(&mut self, cx: &mut Context<Self>) {
        if self.preview.take().is_some() {
            self.rebuild_active();
            cx.notify();
        }
    }

    // --- Convenience accessors for UI components -------------------------

    /// `appearance.translucentSurfaces` — whether surfaces use the
    /// [`VibrancyLayer`] opacities (otherwise opaque Ciel fills).
    pub fn translucent(&self) -> bool {
        self.active.metrics().translucent_surfaces
    }

    /// The surface material: [`Self::translucent`] combined with whether a
    /// background image is showing (`ThemeMetrics::background_active`). Every
    /// surface accessor below resolves through this.
    pub fn surface_material(&self) -> SurfaceMaterial {
        let m = self.active.metrics();
        SurfaceMaterial::new(
            m.translucent_surfaces,
            m.background_active,
            m.glass_transparency,
        )
    }

    /// The terminal surface fill. Opaque unless a background image shows
    /// through (the terminal's own opacity setting is applied by the view).
    pub fn terminal_background(&self) -> Hsla {
        labonair_theme_tokens::UiTheme::content_fill(
            self,
            VibrancyLayer::Terminal,
            self.theme().terminal.background,
        )
    }

    pub fn background(&self) -> Hsla {
        labonair_theme_tokens::UiTheme::content_fill(
            self,
            VibrancyLayer::Canvas,
            self.theme().core.background,
        )
    }

    pub fn foreground(&self) -> Hsla {
        self.theme().core.foreground
    }

    pub fn card(&self) -> Hsla {
        VibrancyLayer::Card.resolve(self.theme().core.card, self.surface_material())
    }

    pub fn muted(&self) -> Hsla {
        self.theme().core.muted
    }

    pub fn muted_foreground(&self) -> Hsla {
        self.theme().core.muted_foreground
    }

    pub fn border(&self) -> Hsla {
        VibrancyLayer::Divider.resolve(self.theme().core.border, self.surface_material())
    }

    pub fn primary(&self) -> Hsla {
        self.theme().core.primary
    }

    pub fn accent(&self) -> Hsla {
        self.theme().core.accent
    }

    /// `--destructive` / status `error` color (severity: error).
    pub fn status_error(&self) -> Hsla {
        self.theme().status.error
    }

    /// `--warning` status color (severity: warning).
    pub fn status_warning(&self) -> Hsla {
        self.theme().status.warning
    }

    /// `--info` status color (severity: info).
    pub fn status_info(&self) -> Hsla {
        self.theme().status.info
    }

    /// `--modified` status color (changed / dirty markers, diff "replaced").
    pub fn status_modified(&self) -> Hsla {
        self.theme().status.modified
    }

    /// `--success` status color (severity: success).
    pub fn status_success(&self) -> Hsla {
        self.theme().status.success
    }

    /// Diff hunk colors use the theme's `diff_*` tokens, or derive from its
    /// status colors when no explicit diff colors are set.
    pub fn diff_hunk_colors(&self) -> DiffHunkColors {
        let theme = self.theme();
        let (added, deleted) = theme.diff.resolve(&theme.status, theme.is_dark);
        let side = |colors: labonair_theme_tokens::DiffSideColors, marker: Hsla| DiffHunkSide {
            background: colors.background,
            hollow_background: colors.hollow_background,
            hollow_border: colors.hollow_border,
            word: colors.word,
            marker,
        };
        DiffHunkColors {
            added: side(added, theme.status.success),
            deleted: side(deleted, theme.status.error),
        }
    }

    /// Layer colors of the diff view (see [`DiffSurface`]).
    pub fn diff_surface(&self) -> DiffSurface {
        let core = &self.theme().core;
        // Layers are mixed over the opaque hue, then carry the canvas alpha so
        // the diff view is as translucent as every other surface.
        let canvas = self.background();
        let solid = Hsla {
            a: 1.0,
            ..core.background
        };
        let fg = core.foreground;
        let over = |alpha: f32| solid.blend(fg.opacity(alpha)).opacity(canvas.a);
        DiffSurface {
            code: canvas,
            gutter: over(0.03),
            gutter_border: fg.opacity(0.10),
            separator: over(0.055),
            separator_border: fg.opacity(0.08),
            header: over(0.075),
            header_hover: over(0.115),
            header_border: fg.opacity(0.16),
            line_number: fg.opacity(0.32),
            line_number_changed: fg.opacity(0.62),
            filler: fg.opacity(0.07),
        }
    }

    /// The code editor's own surface.
    pub fn editor_background(&self) -> Hsla {
        VibrancyLayer::Canvas.resolve(
            self.theme().editor_surface().background,
            self.surface_material(),
        )
    }

    /// `--toolbar-background` — the window header / titlebar surface.
    pub fn toolbar(&self) -> Hsla {
        VibrancyLayer::Toolbar.resolve(self.theme().surface.toolbar, self.surface_material())
    }

    /// `--title-bar-background`.
    pub fn title_bar(&self) -> Hsla {
        VibrancyLayer::Toolbar.resolve(self.theme().surface.title_bar, self.surface_material())
    }

    /// `--status-bar-background` — the bottom status bar surface.
    pub fn status_bar(&self) -> Hsla {
        VibrancyLayer::Toolbar.resolve(self.theme().surface.status_bar, self.surface_material())
    }

    /// `--sidebar` background.
    pub fn sidebar_bg(&self) -> Hsla {
        VibrancyLayer::Sidebar.resolve(self.theme().sidebar.background, self.surface_material())
    }

    /// `--sidebar-border`.
    pub fn sidebar_border(&self) -> Hsla {
        VibrancyLayer::Divider.resolve(self.theme().sidebar.border, self.surface_material())
    }

    /// `--sidebar-foreground`.
    pub fn sidebar_fg(&self) -> Hsla {
        self.theme().sidebar.foreground
    }

    /// The active corner-radius scale — the theme's own [`RadiusScale`] after
    /// the `corner_radius_scale` metric (see [`Self::active_theme`]).
    pub fn radius(&self) -> RadiusScale {
        self.active.radius()
    }

    pub fn shadows(&self) -> &Shadows {
        &self.theme().shadows
    }

    /// Animation timings for the active theme — zero durations when the
    /// `reduce_motion` metric is set.
    pub fn animation(&self) -> &Animation {
        self.active.animation()
    }

    /// Canonical hover/focus fill for interactive rows, menu items and ghost
    /// buttons.
    pub fn hover_fill(&self) -> Hsla {
        self.accent()
    }

    /// Canonical selected/active fill for list selection (Explorer rows,
    /// command-palette results, active tab, active nav item): Ciel's
    /// `--surface-sunken` — no accent tint; hover stays neutral
    /// ([`Self::hover_fill`]).
    pub fn selected_fill(&self) -> Hsla {
        self.theme().surface.sunken
    }

    /// The accent (`--accent` blue) marker for genuinely active/changed state
    /// (toggled icons, search-match highlights) — never a row selection.
    pub fn selected_accent(&self) -> Hsla {
        self.primary()
    }

    /// Scrollbar thumb color for panels that keep a visible scrollbar
    /// (Explorer, SFTP, Settings, Snippets, AI pickers): by default the foreground
    /// at 22% alpha.
    pub fn scrollbar_thumb(&self) -> Hsla {
        self.theme().scrollbar_palette().thumb
    }

    pub fn scrollbar_thumb_hover(&self) -> Hsla {
        self.theme().scrollbar_palette().thumb_hover
    }

    /// The resolved typography of `role` (ADR 0010).
    pub fn font_spec(&self, role: FontRole) -> &FontSpec {
        self.metrics.typography.get(role)
    }

    /// The GPUI [`Font`] for `role` (see [`FontSpec::to_font`]).
    pub fn font(&self, role: FontRole) -> Font {
        self.font_spec(role).to_font()
    }

    /// Font size of `role` in px.
    pub fn font_size(&self, role: FontRole) -> f32 {
        self.font_spec(role).size
    }

    /// Line-height multiple of `role`.
    pub fn line_height(&self, role: FontRole) -> f32 {
        self.font_spec(role).line_height
    }

    /// Line height of `role` in px for a font of `size` px.
    pub fn line_height_px(&self, role: FontRole, size: f32) -> f32 {
        self.font_spec(role).line_height_px(size)
    }

    /// GPUI [`Font`] for UI text.
    pub fn ui_font(&self) -> Font {
        self.font(FontRole::Ui)
    }

    /// GPUI [`Font`] for the code editor buffer.
    pub fn buffer_font(&self) -> Font {
        self.font(FontRole::Editor)
    }

    /// GPUI [`Font`] for the terminal.
    pub fn terminal_font(&self) -> Font {
        self.font(FontRole::Terminal)
    }

    /// Terminal font for bold cells (see [`FontSpec::to_bold_font`]).
    pub fn terminal_bold_font(&self) -> Font {
        self.font_spec(FontRole::Terminal).to_bold_font()
    }

    /// UI font size in pixels.
    pub fn ui_font_size(&self) -> f32 {
        self.font_size(FontRole::Ui)
    }

    /// Code-editor font size in pixels.
    pub fn buffer_font_size(&self) -> f32 {
        self.font_size(FontRole::Editor)
    }

    /// Terminal font size in pixels.
    pub fn terminal_font_size(&self) -> f32 {
        self.font_size(FontRole::Terminal)
    }

    /// Terminal line-height multiple.
    pub fn terminal_line_height(&self) -> f32 {
        self.line_height(FontRole::Terminal)
    }
}

/// Registers the bundled font assets ([`crate::embedded_fonts`]) with
/// GPUI's text system so the UI / terminal / editor render with Inter and
/// JetBrains Mono regardless of what is installed on the system, then
/// publishes the [`crate::FontCatalog`] the typography resolver checks
/// against. Call once at startup, before the settings bridge runs and before
/// opening the window.
pub fn init_fonts(cx: &mut App) {
    if let Err(err) = cx.text_system().add_fonts(crate::embedded_fonts()) {
        // Non-fatal: GPUI falls back to system fonts.
        tracing::warn!(error = %err, "failed to register bundled fonts");
    }
    crate::refresh_font_catalog(cx);
}

/// App-wide handle to the [`ThemeStore`] entity.
pub struct GlobalTheme(pub Entity<ThemeStore>);

impl Global for GlobalTheme {}

/// Creates the [`ThemeStore`] from the given appearance and installs it as the
/// [`GlobalTheme`]. Returns the entity so the caller can observe it / wire up
/// system appearance changes.
pub fn init(appearance: WindowAppearance, cx: &mut App) -> Entity<ThemeStore> {
    let store = cx.new(|_cx| ThemeStore::new(appearance));
    cx.set_global(GlobalTheme(store.clone()));

    // mirror the store's cached `ActiveTheme` into a global so
    // `App`-level code can read colour+metric without the store entity. The
    // observer only fires on `cx.notify()` — i.e. a real colour or metric
    // change, never per frame.
    cx.set_global(GlobalActiveTheme(store.read(cx).active_theme().clone()));
    cx.observe(&store, |store, cx| {
        let active = store.read(cx).active_theme().clone();
        cx.set_global(GlobalActiveTheme(active));
    })
    .detach();

    store
}

/// The [`ThemeStore`] entity from the global. Panics if [`init`] has not run.
pub fn theme_store(cx: &App) -> Entity<ThemeStore> {
    cx.global::<GlobalTheme>().0.clone()
}

/// The currently active [`Theme`] from the global. Panics if [`init`] has not run.
pub fn active_theme(cx: &App) -> &Theme {
    cx.global::<GlobalTheme>().0.read(cx).theme()
}

/// The backdrop fill for modal overlays (command palette, dialogs, sheets,
/// picker popovers): black at 30 % in both light and dark, so it is a fixed
/// value, not a theme token.
pub fn modal_scrim() -> Hsla {
    gpui::black().opacity(0.30)
}

/// Visible-scrollbar track/thumb thickness, in px.
pub const SCROLLBAR_SIZE: f32 = 10.0;

/// Popover/menu padding density (deferred visual item **D5**). Values are the
/// reference Tailwind classes converted to px:
/// - container: `dropdown-menu` / `context-menu` `p-1.5`, `command` list `p-1`
/// - item: `px-3 py-2` with `gap-2.5` (menu) / `gap-2` (command)
/// - popover shell: `popover` `p-4` with `gap-4`
pub mod menu_metrics {
    /// `dropdown-menu` / `context-menu` container `p-1.5`.
    pub const CONTAINER_PAD: f32 = 6.0;
    /// Menu / command item `px-3`.
    pub const ITEM_PAD_X: f32 = 12.0;
    /// Menu / command item `py-2`.
    pub const ITEM_PAD_Y: f32 = 8.0;
    /// `popover` shell `p-4` / `gap-4`.
    pub const POPOVER_PAD: f32 = 16.0;
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{FontFeatures, FontWeight, TestAppContext};

    #[test]
    fn modal_scrim_matches_reference_dialog_overlay() {
        let s = modal_scrim();
        assert_eq!((s.h, s.s, s.l), (0.0, 0.0, 0.0));
        assert!((s.a - 0.30).abs() < 1e-6);
    }

    #[test]
    fn polish_metrics_match_reference_css() {
        // D2 — `.themed-scrollbar::-webkit-scrollbar { width: 10px }`
        assert_eq!(SCROLLBAR_SIZE, 10.0);
        // D5 — menu/popover padding density.
        assert_eq!(menu_metrics::CONTAINER_PAD, 6.0); // p-1.5
        assert_eq!(menu_metrics::ITEM_PAD_X, 12.0); // px-3
        assert_eq!(menu_metrics::ITEM_PAD_Y, 8.0); // py-2
        assert_eq!(menu_metrics::POPOVER_PAD, 16.0); // p-4
    }

    #[gpui::test]
    fn polish_fills_derive_from_the_active_theme(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let store = cx.new(|_| ThemeStore::new(WindowAppearance::Dark));
            let s = store.read(cx);
            // D1 — hover stays neutral (`focus:bg-accent`); selection is
            // Ciel's `--surface-sunken` fill (no accent tint), while the
            // accent marker stays the primary colour.
            assert_eq!(s.hover_fill(), s.accent());
            assert_eq!(s.selected_fill(), s.theme().surface.sunken);
            assert_eq!(s.selected_accent(), s.primary());
            // D2 — thumbs follow the theme's scrollbar colors.
            let scrollbar = s.theme().scrollbar_palette();
            assert_eq!(s.scrollbar_thumb(), scrollbar.thumb);
            assert_eq!(s.scrollbar_thumb_hover(), scrollbar.thumb_hover);
        });
    }

    #[gpui::test]
    fn preference_resolves_to_the_right_theme(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let store = cx.new(|_| ThemeStore::new(WindowAppearance::Dark));
            store.update(cx, |s, cx| {
                assert!(s.theme().is_dark, "system Dark → dark theme");

                s.set_preference(ThemePreference::Light, cx);
                assert_eq!(s.mode(), ThemeMode::Light);
                assert!(!s.theme().is_dark);

                s.set_preference(ThemePreference::Dark, cx);
                assert!(s.theme().is_dark);

                s.set_preference(ThemePreference::System, cx);
                assert!(s.theme().is_dark, "back to System, system is Dark");
            });
        });
    }

    #[gpui::test]
    fn follows_system_appearance_when_preference_is_system(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let store = cx.new(|_| ThemeStore::new(WindowAppearance::Dark));
            store.update(cx, |s, cx| {
                assert!(s.theme().is_dark);
                s.set_system_appearance(WindowAppearance::Light, cx);
                assert_eq!(s.mode(), ThemeMode::Light);
                assert!(!s.theme().is_dark);

                // With an explicit preference, system changes don't move the theme.
                s.set_preference(ThemePreference::Dark, cx);
                s.set_system_appearance(WindowAppearance::VibrantLight, cx);
                assert!(s.theme().is_dark);
            });
        });
    }

    #[gpui::test]
    fn custom_theme_overrides_then_falls_back(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let store = cx.new(|_| ThemeStore::new(WindowAppearance::Dark));
            store.update(cx, |s, cx| {
                assert!(s.theme().is_dark);
                s.set_custom_theme(Some(Theme::light()), cx);
                assert!(s.has_custom_theme());
                assert!(!s.theme().is_dark, "custom theme overrides resolved mode");

                s.set_custom_theme(None, cx);
                assert!(!s.has_custom_theme());
                assert!(s.theme().is_dark, "falls back to the dark default");
            });
        });
    }

    #[gpui::test]
    fn hover_preview_overrides_then_reverts(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let store = cx.new(|_| ThemeStore::new(WindowAppearance::Dark));
            store.update(cx, |s, cx| {
                s.set_custom_theme(Some(Theme::light()), cx);
                s.preview_registry_theme("default", cx);
                assert!(s.theme().is_dark, "preview overrides the theme");
                s.cancel_preview(cx);
                assert!(!s.theme().is_dark, "cancel reverts");
            });
        });
    }

    #[gpui::test]
    fn accessors_read_from_the_active_theme(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let store = cx.new(|_| ThemeStore::new(WindowAppearance::Light));
            let s = store.read(cx);
            let t = s.theme();
            // Opaque by default: accessors return the theme colors untouched.
            assert!(!s.translucent());
            assert_eq!(s.background(), t.core.background);
            assert_eq!(s.foreground(), t.core.foreground);
            assert_eq!(s.card(), t.core.card);
            assert_eq!(s.muted(), t.core.muted);
            assert_eq!(s.muted_foreground(), t.core.muted_foreground);
            assert_eq!(s.border(), t.core.border);
            assert_eq!(s.primary(), t.core.primary);
            assert_eq!(s.accent(), t.core.accent);
            assert_eq!(s.radius(), t.radius);
            assert_eq!(s.shadows(), &t.shadows);
            assert_eq!(s.animation(), &t.animation);
        });
    }

    #[gpui::test]
    fn typography_flows_through_metrics_and_survives_theme_changes(cx: &mut TestAppContext) {
        use labonair_theme_tokens::{Typography, TypographyInput};
        cx.update(|cx| {
            let store = cx.new(|_| ThemeStore::new(WindowAppearance::Dark));
            store.update(cx, |s, cx| {
                let base_term = s.terminal_font_size();
                let mut input = TypographyInput::default();
                input.terminal.size = base_term + 7.0;
                input.editor.size = 21.0;
                input.terminal.family = "Iosevka".to_string();
                let typography = Typography::resolve(&input, &|name| Some(name.to_string()));
                s.set_metrics(
                    ThemeMetrics {
                        typography: std::sync::Arc::new(typography),
                        ..s.metrics().clone()
                    },
                    cx,
                );
                assert_eq!(s.terminal_font_size(), base_term + 7.0);
                assert_eq!(s.buffer_font_size(), 21.0);
                assert_eq!(s.terminal_font().family.as_ref(), "Iosevka");
                assert_eq!(
                    s.active_theme().metrics().typography.terminal.family,
                    "Iosevka"
                );

                // Switching the colour theme leaves typography alone.
                s.set_custom_theme(Some(Theme::light()), cx);
                assert_eq!(s.terminal_font_size(), base_term + 7.0);
            });
        });
    }

    #[gpui::test]
    fn font_accessors_build_expected_gpui_fonts(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let store = cx.new(|_| ThemeStore::new(WindowAppearance::Dark));
            let s = store.read(cx);

            let ui = s.ui_font();
            assert_eq!(ui.family.as_ref(), crate::UI_FONT_FAMILY);
            assert_eq!(ui.weight, FontWeight::NORMAL);
            assert!(ui
                .fallbacks
                .as_ref()
                .unwrap()
                .fallback_list()
                .contains(&".SystemUIFont".to_string()));

            let term = s.terminal_font();
            assert_eq!(term.family.as_ref(), crate::MONO_FONT_FAMILY);
            assert_eq!(term.weight, FontWeight::NORMAL);
            // Ligatures on by default → calt is not disabled.
            assert_ne!(term.features, FontFeatures::disable_ligatures());
            assert!(term
                .fallbacks
                .as_ref()
                .unwrap()
                .fallback_list()
                .contains(&"Menlo".to_string()));

            assert_eq!(s.buffer_font().family.as_ref(), crate::MONO_FONT_FAMILY);
            assert_eq!(s.terminal_font_size(), 14.0);
            assert_eq!(s.terminal_line_height(), 1.05);
        });
    }

    #[gpui::test]
    fn set_active_theme_resolves_through_the_registry_and_follows_mode(cx: &mut TestAppContext) {
        // A user family with a light and a dark variant that only override
        // `primary`. Selecting it must apply that token and follow the mode.
        let dir =
            std::env::temp_dir().join(format!("labonair-store-themes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("neon.json"),
            r##"{ "name": "Neon", "themes": [
                { "name": "Neon Dark",  "appearance": "dark",  "colors": { "primary": "#39ff14" } },
                { "name": "Neon Light", "appearance": "light", "colors": { "primary": "#0a7d00" } } ] }"##,
        )
        .unwrap();

        cx.update(|cx| {
            let store = cx.new(|_| ThemeStore::new(WindowAppearance::Dark));
            store.update(cx, |s, cx| {
                s.reload_user_themes(&dir, cx);
                assert!(s.list_themes().iter().any(|m| m.family == "Neon"));

                // id = "<file stem>/<variant name>"
                s.set_active_theme("neon/Neon Dark", cx).unwrap();
                assert_eq!(s.active_theme_id(), "neon/Neon Dark");
                assert_eq!(crate::to_rgb8(s.primary()), [0x39, 0xff, 0x14]);
                // Untouched token still the dark default.
                assert_eq!(s.background(), Theme::dark().core.background);

                // Switching the resolved mode re-resolves to the light variant.
                s.set_preference(ThemePreference::Light, cx);
                assert_eq!(crate::to_rgb8(s.primary()), [0x0a, 0x7d, 0x00]);

                // Unknown id → error, active theme unchanged.
                assert!(s.set_active_theme("Bogus/Nope", cx).is_err());
                assert_eq!(crate::to_rgb8(s.primary()), [0x0a, 0x7d, 0x00]);

                // Back to built-in.
                s.set_active_theme("default", cx).unwrap();
                assert_eq!(s.active_theme_id(), "default");
                assert_eq!(s.primary(), Theme::light().core.primary);
            });
        });

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui::test]
    fn each_mode_uses_its_own_theme_family(cx: &mut TestAppContext) {
        let dir = std::env::temp_dir().join(format!("labonair-store-modes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for (stem, light, dark) in [
            ("neon", "#0a7d00", "#39ff14"),
            ("rose", "#aa0044", "#ff3377"),
        ] {
            std::fs::write(
                dir.join(format!("{stem}.json")),
                format!(
                    r##"{{ "name": "{stem}", "themes": [
                    {{ "name": "{stem} Dark",  "appearance": "dark",  "colors": {{ "primary": "{dark}" }} }},
                    {{ "name": "{stem} Light", "appearance": "light", "colors": {{ "primary": "{light}" }} }} ] }}"##
                ),
            )
            .unwrap();
        }

        cx.update(|cx| {
            let store = cx.new(|_| ThemeStore::new(WindowAppearance::Dark));
            store.update(cx, |s, cx| {
                s.reload_user_themes(&dir, cx);
                s.set_mode_themes("rose", "neon", cx).unwrap();
                assert_eq!(crate::to_rgb8(s.primary()), [0x39, 0xff, 0x14]);
                s.set_preference(ThemePreference::Light, cx);
                assert_eq!(crate::to_rgb8(s.primary()), [0xaa, 0x00, 0x44]);
                s.set_preference(ThemePreference::Dark, cx);
                assert_eq!(crate::to_rgb8(s.primary()), [0x39, 0xff, 0x14]);
                assert_eq!(s.mode_themes(), ("rose", "neon"));
            });
        });
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui::test]
    fn reload_user_themes_live_swaps_and_drops_a_vanished_family(cx: &mut TestAppContext) {
        let dir = std::env::temp_dir().join(format!("labonair-store-live-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("live.json");
        std::fs::write(
            &path,
            r##"{ "name": "Live", "themes": [
                { "name": "Live Dark",  "appearance": "dark",  "colors": { "primary": "#111111" } },
                { "name": "Live Light", "appearance": "light", "colors": {} } ] }"##,
        )
        .unwrap();

        cx.update(|cx| {
            let store = cx.new(|_| ThemeStore::new(WindowAppearance::Dark));
            store.update(cx, |s, cx| {
                s.reload_user_themes(&dir, cx);
                s.set_active_theme("Live/Live Dark", cx).unwrap();
                assert_eq!(crate::to_rgb8(s.primary()), [0x11, 0x11, 0x11]);

                // Edit the file on disk, reload → live colour change.
                std::fs::write(
                    &path,
                    r##"{ "name": "Live", "themes": [
                        { "name": "Live Dark",  "appearance": "dark",  "colors": { "primary": "#222222" } },
                        { "name": "Live Light", "appearance": "light", "colors": {} } ] }"##,
                )
                .unwrap();
                s.reload_user_themes(&dir, cx);
                assert_eq!(crate::to_rgb8(s.primary()), [0x22, 0x22, 0x22]);

                // Delete it, reload → falls back to the built-in theme.
                std::fs::remove_file(&path).unwrap();
                s.reload_user_themes(&dir, cx);
                assert_eq!(s.active_theme_id(), "default");
                assert_eq!(s.primary(), Theme::dark().core.primary);
            });
        });

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui::test]
    fn reload_rejects_a_one_mode_edit_and_reports_it(cx: &mut TestAppContext) {
        let dir =
            std::env::temp_dir().join(format!("labonair-store-onemode-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("half.json");
        std::fs::write(
            &path,
            r##"{ "name": "Half", "themes": [
                { "name": "Half Dark",  "appearance": "dark",  "colors": { "primary": "#111111" } },
                { "name": "Half Light", "appearance": "light", "colors": { "primary": "#eeeeee" } } ] }"##,
        )
        .unwrap();

        cx.update(|cx| {
            let store = cx.new(|_| ThemeStore::new(WindowAppearance::Dark));
            store.update(cx, |s, cx| {
                assert!(s.reload_user_themes(&dir, cx).is_empty());
                s.set_active_theme("Half/Half Dark", cx).unwrap();
                s.set_preference(ThemePreference::Light, cx);
                assert_eq!(crate::to_rgb8(s.primary()), [0xee, 0xee, 0xee]);

                // The user deletes the light variant: the file is rejected with
                // a typed report and the store returns to the built-in theme
                // instead of showing the dark variant in light mode.
                std::fs::write(
                    &path,
                    r##"{ "name": "Half", "themes": [
                        { "name": "Half Dark", "appearance": "dark", "colors": { "primary": "#111111" } } ] }"##,
                )
                .unwrap();
                let rejected = s.reload_user_themes(&dir, cx);
                assert_eq!(rejected.len(), 1);
                assert!(rejected[0].path.ends_with("half.json"));
                assert_eq!(s.active_theme_id(), "default");
                assert_eq!(s.primary(), Theme::light().core.primary);
            });
        });

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui::test]
    fn icon_theme_previews_and_activates(cx: &mut TestAppContext) {
        use crate::MATERIAL_ICON_THEME_ID;

        cx.update(|cx| {
            let store = cx.new(|_| ThemeStore::new(WindowAppearance::Dark));
            store.update(cx, |s, cx| {
                assert_eq!(s.active_icon_theme_id(), "default");
                let builtin = s.icon_theme().file_icon_path("main.rs").to_string();

                s.preview_icon_theme(Some(MATERIAL_ICON_THEME_ID), cx)
                    .unwrap();
                assert_ne!(s.icon_theme().file_icon_path("main.rs"), builtin);
                s.preview_icon_theme(Some("bogus"), cx).unwrap_err();
                s.cancel_icon_theme_preview(cx);
                assert_eq!(s.icon_theme().file_icon_path("main.rs"), builtin);

                s.set_active_icon_theme(MATERIAL_ICON_THEME_ID, cx).unwrap();
                assert!(s.set_active_icon_theme("bogus", cx).is_err());
                assert_eq!(s.active_icon_theme_id(), MATERIAL_ICON_THEME_ID);
            });
        });
    }

    #[gpui::test]
    fn active_theme_recomputes_on_colour_and_on_metric_change(cx: &mut TestAppContext) {
        use labonair_theme_tokens::{GlobalActiveTheme, ThemeMetrics, UiDensity};

        let store = cx.update(|cx| init(WindowAppearance::Dark, cx));

        // Baseline: dark colours, default metrics, global mirrors the store.
        cx.update(|cx| {
            assert!(store.read(cx).active_theme().theme().is_dark);
            assert_eq!(store.read(cx).active_theme().density_scale(), 1.0);
            assert_eq!(
                cx.global::<GlobalActiveTheme>().0,
                *store.read(cx).active_theme()
            );
        });

        // Colour change → ActiveTheme (sync) + global (after effects flush).
        cx.update(|cx| store.update(cx, |s, cx| s.set_preference(ThemePreference::Light, cx)));
        cx.update(|cx| {
            assert!(!store.read(cx).active_theme().theme().is_dark);
            assert_eq!(
                cx.global::<GlobalActiveTheme>().0,
                *store.read(cx).active_theme()
            );
        });

        // Metric change → ActiveTheme + global follow, colours untouched.
        cx.update(|cx| {
            store.update(cx, |s, cx| {
                s.set_metrics(
                    ThemeMetrics {
                        density: UiDensity::Compact,
                        corner_radius_scale: 2.0,
                        reduce_motion: true,
                        ..ThemeMetrics::default()
                    },
                    cx,
                );
            })
        });
        cx.update(|cx| {
            let at = store.read(cx).active_theme();
            assert!(!at.theme().is_dark, "metric change leaves colours alone");
            assert!((at.density_scale() - 0.85).abs() < 1e-4);
            assert!(
                (at.radius().md - at.theme().radius.md * 2.0).abs() < 1e-4,
                "corner_radius_scale applied"
            );
            assert_eq!(at.animation().dur_base, std::time::Duration::ZERO);
            assert_eq!(cx.global::<GlobalActiveTheme>().0, *at);
        });
    }

    #[gpui::test]
    fn background_active_survives_a_settings_metric_reapply(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let store = init(WindowAppearance::Dark, cx);
            store.update(cx, |s, cx| s.set_background_active(true, cx));
            assert!(store.read(cx).active_theme().metrics().background_active);
            // A settings re-apply builds metrics with the default `false`.
            store.update(cx, |s, cx| s.set_metrics(ThemeMetrics::default(), cx));
            assert!(store.read(cx).active_theme().metrics().background_active);
            store.update(cx, |s, cx| s.set_background_active(false, cx));
            assert!(!store.read(cx).active_theme().metrics().background_active);
        });
    }

    #[gpui::test]
    fn global_exposes_the_active_theme(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let store = init(WindowAppearance::Light, cx);
            assert!(!active_theme(cx).is_dark);
            store.update(cx, |s, cx| s.set_preference(ThemePreference::Dark, cx));
            assert!(active_theme(cx).is_dark);
            assert_eq!(theme_store(cx).entity_id(), store.entity_id());
        });
    }
}
