// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The `Settings` -> `ThemeStore` bridge (ADR 0010): colour mode, typography,
//! metrics, registry-theme activation and the palette hover-preview.
//! [`install_settings_bridge`] is the only thing that syncs them; every writer
//! (Settings window, palette commands, file watcher, project settings,
//! onboarding) just writes settings.

use gpui::{transparent_black, App, Entity, Window, WindowBackgroundAppearance};

use labonair_settings::content::appearance::{
    Animations, PaneHighlightColor, PaneLayout as PaneLayoutSetting,
};
use labonair_settings::content::general::ThemePref;
use labonair_settings::content::typography::FontConfig;
use labonair_settings::{
    EditorSettings, GeneralSettings, Settings as _, SettingsStore, TerminalSettings, ThemeSettings,
};
use labonair_theme::ThemePreference;
use labonair_theme::{
    parse_color, AnimationLevel, FontInput, FontRole, PaneHighlight, PaneLayout, ThemeMetrics,
    ThemeStore, Typography, TypographyInput, UiDensity, VibrancyLayer,
};

fn font_input(config: FontConfig) -> FontInput {
    FontInput {
        family: config.family,
        size: config.size as f32,
        weight: config.weight,
        line_height: config.line_height,
        ligatures: config.ligatures,
        fallbacks: Vec::new(),
    }
}

/// The three roles' resolved typography from the layered settings. A role
/// whose settings slice is not registered (headless harness) uses the role
/// defaults; families are checked against the shared [`labonair_theme::FontCatalog`]
/// (before it exists — tests — every name counts as installed).
pub fn typography_from_settings(cx: &App) -> Typography {
    let mut input = TypographyInput::default();
    if let Some(s) = ThemeSettings::try_get(cx) {
        input.ui = font_input(s.font());
    }
    if let Some(s) = EditorSettings::try_get(cx) {
        input.editor = font_input(s.font());
    }
    if let Some(s) = TerminalSettings::try_get(cx) {
        input.terminal = FontInput {
            fallbacks: s.font_fallbacks(),
            ..font_input(s.font())
        };
    }
    match labonair_theme::font_catalog(cx) {
        Some(catalog) => Typography::resolve(&input, &|name| catalog.installed(name)),
        None => Typography::resolve(&input, &|name| Some(name.to_string())),
    }
}

/// Resolve the configured motion level into the level the UI renders with.
///
/// `system` should follow macOS "Reduce motion"
/// (`NSWorkspace.accessibilityDisplayShouldReduceMotion`), but GPUI 0.2.2 does
/// not expose it and reading it needs `unsafe` Objective-C FFI.
/// The OS preference is not read yet: `system` behaves like `full`. The only route
/// is `objc2-app-kit` (`NSWorkspace::accessibilityDisplayShouldReduceMotion`, a safe
/// wrapper that needs the `NSWorkspace`/`NSAccessibility` features and a macOS-only
/// dependency edge into this crate plus a change notification for live
/// updates).
fn resolve_animations(configured: Animations) -> AnimationLevel {
    match configured {
        Animations::System | Animations::Full => AnimationLevel::Full,
        Animations::Reduced => AnimationLevel::Reduced,
        Animations::Off => AnimationLevel::Off,
    }
}

/// Build the [`ThemeMetrics`] from the layered `ThemeSettings`
/// (`appearance` area). Returns `None` if the `SettingsStore` global was never
/// installed (a headless harness) — callers then leave the store's default
/// metrics in place.
pub fn theme_metrics_from_settings(cx: &App) -> Option<ThemeMetrics> {
    let s = ThemeSettings::try_get(cx)?;
    let animations = resolve_animations(s.animations());
    Some(ThemeMetrics {
        typography: std::sync::Arc::new(typography_from_settings(cx)),
        density: UiDensity::from_str_or_default(s.ui_density()),
        corner_radius_scale: s.corner_radius_scale(),
        reduce_motion: animations.is_reduced(),
        animations,
        pane_layout: match s.pane_layout() {
            PaneLayoutSetting::Comfortable => PaneLayout::Comfortable,
            PaneLayoutSetting::Compact => PaneLayout::Compact,
        },
        pane_highlight: s
            .pane_highlight()
            .then(|| match s.pane_highlight_color() {
                PaneHighlightColor::Theme => Some(None),
                // An unreadable colour means no outline, not the theme's.
                PaneHighlightColor::Hex(hex) => parse_color(&hex).ok().map(Some),
            })
            .flatten()
            .map(|color| PaneHighlight {
                color,
                opacity: s.pane_highlight_opacity() as f32 / 100.0,
                single: s.pane_highlight_single(),
            }),
        // Owned by the background capability: `ThemeStore::set_metrics`
        // keeps the live value, `set_background_active` changes it.
        background_active: false,
        translucent_surfaces: s.translucent_surfaces(),
        glass_transparency: s.glass_transparency(),
    })
}

/// The native window material for the `appearance.translucentSurfaces`
/// setting: the blurred desktop material when on, an opaque window otherwise.
/// Use for every `WindowOptions::window_background`. On macOS the window is
/// merely transparent and [`apply_window_blur`] adds the blur, because gpui's
/// `Blurred` has no adjustable radius.
pub fn window_background(cx: &App) -> WindowBackgroundAppearance {
    match ThemeSettings::try_get(cx) {
        Some(s) if s.translucent_surfaces() => {
            if cfg!(target_os = "macos") {
                WindowBackgroundAppearance::Transparent
            } else {
                WindowBackgroundAppearance::Blurred
            }
        }
        _ => WindowBackgroundAppearance::Opaque,
    }
}

/// Set the native blur radius behind a translucent window from
/// `appearance.glassBlur` (0 when the window is opaque). Call from every
/// window's build closure; [`apply_theme_metrics`] re-applies it live.
#[cfg(target_os = "macos")]
pub fn apply_window_blur(window: &Window, cx: &App) {
    use objc2::rc::Retained;
    use objc2_app_kit::NSView;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGSMainConnectionID() -> u32;
        fn CGSSetWindowBackgroundBlurRadius(cid: u32, window: u32, radius: i32) -> i32;
    }

    let radius = match ThemeSettings::try_get(cx) {
        Some(s) if s.translucent_surfaces() => i32::from(s.glass_blur()),
        _ => 0,
    };
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::AppKit(h) = handle.as_raw() else {
        return;
    };
    // SAFETY: `ns_view` is the live content view of this window, and we are
    // on the main thread (called from window/settings callbacks).
    let Some(view) = (unsafe { Retained::retain(h.ns_view.as_ptr().cast::<NSView>()) }) else {
        return;
    };
    let Some(ns_window) = view.window() else {
        return;
    };
    // SAFETY: private-but-stable WindowServer call (also used by gpui itself
    // on older macOS); the id is this window's number.
    unsafe {
        CGSSetWindowBackgroundBlurRadius(
            CGSMainConnectionID(),
            ns_window.windowNumber() as u32,
            radius,
        );
    }
}

#[cfg(not(target_os = "macos"))]
pub fn apply_window_blur(_window: &Window, _cx: &App) {}

/// Re-apply [`window_background`] and the blur radius to every open window so
/// changing the settings takes effect live.
fn apply_window_material(cx: &mut App) {
    let background = window_background(cx);
    for handle in cx.windows() {
        handle
            .update(cx, |_, window, cx| {
                window.set_background_appearance(background);
                apply_window_blur(window, cx);
            })
            .ok();
    }
}

/// Keep runtime theme metrics and open windows in sync with appearance settings.
pub(crate) fn apply_theme_metrics(theme: &Entity<ThemeStore>, cx: &mut App) {
    if let Some(metrics) = theme_metrics_from_settings(cx) {
        theme.update(cx, |t, cx| t.set_metrics(metrics, cx));
        apply_window_material(cx);
        apply_font_smoothing(cx);
    }
}

/// Coverage gamma for an `appearance.fontSmoothing` value. Glyph alpha `a`
/// becomes `a^gamma`: below 1.0 thickens/darkens strokes, above 1.0 thins them.
/// `"system"` and unknown values leave rasterisation untouched.
pub(crate) fn smoothing_gamma(level: &str) -> f32 {
    match level {
        "none" => 1.5,
        "light" => 1.2,
        "medium" => 0.85,
        "strong" => 0.7,
        _ => 1.0,
    }
}

/// Apply `appearance.fontSmoothing` app-wide. CoreText ignores the
/// `AppleFontSmoothing` default once the process runs, so we use the vendored
/// gpui's glyph-coverage gamma instead (`vendor/gpui`, `[patch.crates-io]`).
/// Applies live: the gamma is part of the glyph atlas key, so text everywhere
/// (editor, terminal, UI) re-rasterises on the next frame; no restart needed.
fn apply_font_smoothing(cx: &App) {
    if let Some(s) = ThemeSettings::try_get(cx) {
        gpui::set_glyph_coverage_gamma(smoothing_gamma(s.font_smoothing()));
    }
}

/// Install the one `Settings` -> `ThemeStore` bridge: apply the current
/// settings now, then re-apply on every `SettingsStore` change, whoever wrote
/// it (ADR 0010). Call once at startup after `init_fonts` and the settings
/// init; the body ([`apply_prefs_to_theme`]) is crate-private so no writer
/// can sync the theme on its own.
pub fn install_settings_bridge(theme: &Entity<ThemeStore>, cx: &mut App) {
    apply_prefs_to_theme(theme, cx);
    if cx.has_global::<SettingsStore>() {
        let theme = theme.clone();
        cx.observe_global::<SettingsStore>(move |cx| apply_prefs_to_theme(&theme, cx))
            .detach();
    }
}

/// Derive the whole [`ThemeStore`] state from the layered settings: colour
/// mode, typography + metrics, editor syntax theme, the persisted registry
/// theme/variant and the icon theme. Idempotent — every setter
/// no-ops on an unchanged value, so it is cheap to run on each settings
/// change.
pub(crate) fn apply_prefs_to_theme(theme: &Entity<ThemeStore>, cx: &mut App) {
    // App color-mode preference (`general.theme`) — system / light / dark.
    if let Some(g) = GeneralSettings::try_get(cx) {
        let pref = match g.theme_pref() {
            ThemePref::Light => ThemePreference::Light,
            ThemePref::Dark => ThemePreference::Dark,
            ThemePref::System => ThemePreference::System,
        };
        theme.update(cx, |t, cx| t.set_preference(pref, cx));
    }

    apply_theme_metrics(theme, cx);

    let appearance = ThemeSettings::try_get(cx).cloned();
    let editor_theme_slug = EditorSettings::try_get(cx)
        .map(|s| s.editor_theme().to_string())
        .unwrap_or_else(|| "atomone".to_string());
    if let Some(id) = labonair_theme::EditorThemeId::from_slug(&editor_theme_slug) {
        theme.update(cx, |t, cx| t.set_editor_theme(id, cx));
    }

    // Activate the theme chosen for the resolved mode (`"default"` = built-in).
    let (light, dark) = appearance.as_ref().map_or_else(
        || ("default".to_string(), "default".to_string()),
        |s| (s.light_theme().to_string(), s.dark_theme().to_string()),
    );
    if theme
        .update(cx, |t, cx| t.set_mode_themes(light, dark, cx))
        .is_err()
    {
        // Stale id (e.g. a deleted theme) — fall back to the built-in.
        theme.update(cx, |t, cx| {
            let _ = t.set_mode_themes("default", "default", cx);
        });
    }
    let variant_overrides = appearance
        .as_ref()
        .map(|s| s.theme_variant_overrides())
        .unwrap_or_default();
    apply_stored_theme_variant(&variant_overrides, theme, cx);

    // Icon theme (`""` / `"default"` → built-in glyph set). The initial
    // catalog is embedded and deterministic.
    let icon_theme = appearance
        .as_ref()
        .map(|s| s.icon_theme().to_string())
        .unwrap_or_else(|| "default".to_string());
    let icon_id = if icon_theme.is_empty() {
        "default"
    } else {
        icon_theme.as_str()
    };
    if theme
        .update(cx, |t, cx| t.set_active_icon_theme(icon_id, cx))
        .is_err()
    {
        theme.update(cx, |t, cx| {
            let _ = t.set_active_icon_theme("default", cx);
        });
    }

    sync_gpui_component_theme(theme, cx);
}

/// Mirror this app's resolved palette into gpui-component's own,
/// otherwise-independent global `Theme` (`gpui_component::init`'s state).
///
/// Every real text input in the app (`ui-kit::text_field`/`field_input`,
/// wrapping `gpui_component::input::Input`) reads its background, border,
/// focus-ring, caret and text-selection colours straight off this global —
/// left unsynced, those all render in gpui-component's own shipped defaults
/// instead of the active Labonair theme, which on a custom/dark palette can
/// put the focus border and caret at effectively zero contrast against the
/// surrounding chrome (looks like clicking/focusing the field "does
/// nothing"). `primary` was the only token bridged historically (for
/// `Switch`'s on-colour); this now covers every token `Input` actually
/// paints with.
fn sync_gpui_component_theme(theme: &Entity<ThemeStore>, cx: &mut App) {
    if !cx.has_global::<gpui_component::Theme>() {
        // `gpui_component::init` hasn't run (headless/test contexts) — nothing
        // to sync into.
        return;
    }
    let core = theme.read(cx).theme().core.clone();
    let translucent = theme.read(cx).translucent();
    let material = theme.read(cx).surface_material();
    let ui_family = theme.read(cx).font_spec(FontRole::Ui).family.clone();
    let editor = theme.read(cx).font_spec(FontRole::Editor).clone();
    let t = gpui_component::Theme::global_mut(cx);
    // Fonts: `Root`, `Tooltip`, popovers and the input search/context menus
    // read the family straight from this global (default `.SystemUIFont`,
    // Menlo), so anything they render outside `themed_root` ignored the
    // typography settings. `font_size` is deliberately left alone: `Root`
    // feeds it into the window's rem size (ADR 0010 §7).
    t.font_family = ui_family.into();
    t.mono_font_family = editor.family.into();
    t.mono_font_size = gpui::px(editor.size);
    t.primary = core.primary;
    t.primary_hover = core.primary;
    t.primary_active = core.primary;
    t.primary_foreground = core.primary_foreground;
    // `gpui_component::Root` paints this color behind the full app tree. Keep
    // that foundation layer clear so each owned surface reveals GPUI's native
    // blurred window material exactly once.
    t.background = if translucent {
        transparent_black()
    } else {
        core.background
    };
    t.foreground = core.foreground;
    t.border = VibrancyLayer::Divider.resolve(core.border, material);
    t.input = VibrancyLayer::Control.resolve(core.input, material);
    t.ring = core.ring;
    t.muted = core.muted;
    t.muted_foreground = core.muted_foreground;
    t.accent = core.accent;
    t.accent_foreground = core.accent_foreground;
    t.popover = VibrancyLayer::Popover.resolve(core.popover, material);
    // Input's own colours: caret uses `primary` so it reads as the same
    // "active" colour as a row/tab selection bar elsewhere in the app;
    // selection is `primary` at a stronger alpha than the row-selection fill
    // (0.16) since a text highlight needs to stay legible against the glyphs
    // painted on top of it, not just mark "this row is current".
    t.caret = core.primary;
    t.selection = core.primary.opacity(0.35);
}

/// Re-apply the persisted `themeVariantOverrides[family][mode]` selection to the
/// active registry family for the currently-resolved appearance.
pub(crate) fn apply_stored_theme_variant(
    overrides: &std::collections::BTreeMap<String, serde_json::Value>,
    theme: &Entity<ThemeStore>,
    cx: &mut App,
) {
    let (family, appearance) = {
        let t = theme.read(cx);
        let Some(family) = t.registry().family_of(&t.active_theme_id()) else {
            return;
        };
        let appearance = match t.mode() {
            labonair_theme::ThemeMode::Dark => "dark",
            labonair_theme::ThemeMode::Light => "light",
        };
        (family, appearance)
    };
    let key = overrides
        .get(&family)
        .and_then(|v| v.get(appearance))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    theme.update(cx, |t, cx| t.set_registry_variant(key, cx));
}

/// Live hover-preview of a theme by id (`Some`) or revert (`None`) — no
/// persistence. Used by the command palette's Themes sub-page.
pub(crate) fn preview_app_theme(id: Option<&str>, theme: &Entity<ThemeStore>, cx: &mut App) {
    match id {
        None => theme.update(cx, |t, cx| t.cancel_preview(cx)),
        Some(id) => theme.update(cx, |t, cx| t.preview_registry_theme(id, cx)),
    }
}

/// Persist `id` as the theme of light (`dark == false`) or dark mode.
pub(crate) fn set_mode_theme(dark: bool, id: &str, cx: &mut App) {
    let id_owned = id.to_string();
    if cx.has_global::<SettingsStore>() {
        let _ = cx
            .global_mut::<SettingsStore>()
            .update_user_settings(move |c| {
                if dark {
                    c.appearance.dark_theme = Some(id_owned);
                } else {
                    c.appearance.light_theme = Some(id_owned);
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AppContext as _, TestAppContext};
    use labonair_settings::{SettingsContent, SettingsLayer, SettingsStore};

    #[test]
    fn smoothing_levels_map_monotonically_to_coverage_gamma() {
        assert_eq!(smoothing_gamma("system"), 1.0);
        assert_eq!(smoothing_gamma("bogus"), 1.0);
        let order = ["none", "light", "system", "medium", "strong"].map(smoothing_gamma);
        assert!(order.windows(2).all(|w| w[0] > w[1]));
        // Real effect: strong thickens a half-coverage pixel, none thins it.
        let mut strong = [128u8];
        gpui::apply_coverage_gamma(&mut strong, smoothing_gamma("strong"));
        let mut none = [128u8];
        gpui::apply_coverage_gamma(&mut none, smoothing_gamma("none"));
        assert!(strong[0] > 128 && none[0] < 128);
    }

    fn install_store(cx: &mut App, content: SettingsContent) {
        let path = std::env::temp_dir().join(format!(
            "labonair-theme-ui-test-{}.json",
            uuid::Uuid::new_v4()
        ));
        let mut store = SettingsStore::new(path);
        store.register_setting::<labonair_settings::TerminalSettings>();
        store.register_setting::<labonair_settings::EditorSettings>();
        store.register_setting::<ThemeSettings>();
        store.set_layer(SettingsLayer::User, content);
        cx.set_global(store);
    }

    #[test]
    fn animations_resolve_to_levels() {
        assert_eq!(resolve_animations(Animations::System), AnimationLevel::Full);
        assert_eq!(resolve_animations(Animations::Full), AnimationLevel::Full);
        assert_eq!(
            resolve_animations(Animations::Reduced),
            AnimationLevel::Reduced
        );
        assert_eq!(resolve_animations(Animations::Off), AnimationLevel::Off);
    }

    #[gpui::test]
    fn metrics_carry_animation_level_and_pane_layout(cx: &mut TestAppContext) {
        let mut content = SettingsContent::default();
        content.appearance.animations = Some(Animations::Off);
        content.appearance.pane_layout = Some(PaneLayoutSetting::Compact);
        cx.update(|cx| {
            install_store(cx, content);
            let m = theme_metrics_from_settings(cx).expect("settings store installed");
            assert_eq!(m.animations, AnimationLevel::Off);
            assert!(m.reduce_motion);
            assert_eq!(m.pane_layout, PaneLayout::Compact);
            assert_eq!(m.pane_gap(), 0.0);
        });
    }

    #[gpui::test]
    fn pane_highlight_metrics_follow_settings(cx: &mut TestAppContext) {
        let mut content = SettingsContent::default();
        content.appearance.pane_highlight = Some(true);
        content.appearance.pane_highlight_color = Some(PaneHighlightColor::Theme);
        content.appearance.pane_highlight_opacity = Some(50);
        cx.update(|cx| {
            install_store(cx, content);
            let m = theme_metrics_from_settings(cx).expect("settings store installed");
            assert_eq!(
                m.pane_highlight,
                Some(PaneHighlight {
                    color: None,
                    opacity: 0.5,
                    single: false,
                })
            );
        });
    }

    #[gpui::test]
    fn typography_snapshot_reads_every_role_from_settings(cx: &mut TestAppContext) {
        let mut content = SettingsContent::default();
        content.terminal.terminal_font_size = Some(18);
        content.editor.editor_font_family = Some("\"Fira Code\", monospace".to_string());
        content.appearance.app_font_weight =
            Some(labonair_settings::content::typography::FontWeight(500));
        cx.update(|cx| {
            install_store(cx, content);
            let t = typography_from_settings(cx);
            assert_eq!(t.terminal.size, 18.0);
            // No catalog in a headless harness: every name counts as installed.
            assert_eq!(t.editor.family, "Fira Code");
            assert_eq!(t.ui.weight, 500);
            assert_eq!(t.ui.family, "Inter");
        });
    }

    #[gpui::test]
    fn bridge_mirrors_fonts_into_gpui_component_theme(cx: &mut TestAppContext) {
        let mut content = SettingsContent::default();
        content.appearance.app_font_family = Some("Georgia".to_string());
        content.editor.editor_font_family = Some("Courier New".to_string());
        cx.update(|cx| {
            install_store(cx, content);
            gpui_component::init(cx);
            let theme = cx.new(|_| ThemeStore::new(gpui::WindowAppearance::Dark));
            install_settings_bridge(&theme, cx);
            let t = gpui_component::Theme::global(cx);
            assert_eq!(t.font_family.as_ref(), "Georgia");
            assert_eq!(t.mono_font_family.as_ref(), "Courier New");
        });
        // Live change reaches it too (observers activate after the first update).
        cx.update(|cx| {
            cx.global_mut::<SettingsStore>()
                .update_user_settings(|c| c.appearance.app_font_family = Some("Menlo".into()))
                .expect("write settings");
        });
        cx.run_until_parked();
        cx.update(|cx| {
            assert_eq!(
                gpui_component::Theme::global(cx).font_family.as_ref(),
                "Menlo"
            );
        });
    }

    #[gpui::test]
    fn bridge_re_derives_the_theme_on_any_settings_write(cx: &mut TestAppContext) {
        let theme = cx.update(|cx| {
            install_store(cx, SettingsContent::default());
            let theme = cx.new(|_| ThemeStore::new(gpui::WindowAppearance::Dark));
            install_settings_bridge(&theme, cx);
            assert_eq!(theme.read(cx).terminal_font_size(), 14.0);
            theme
        });
        // A writer that knows nothing about the theme (terminal zoom command,
        // file watcher, project layer…) still reaches the store.
        cx.update(|cx| {
            cx.global_mut::<SettingsStore>()
                .update_user_settings(|c| {
                    c.terminal.terminal_font_size = Some(20);
                    c.editor.editor_font_ligatures = Some(false);
                    c.appearance.app_font_size = Some(15);
                })
                .expect("write settings");
        });
        cx.run_until_parked();
        cx.update(|cx| {
            let t = theme.read(cx);
            assert_eq!(t.terminal_font_size(), 20.0);
            assert_eq!(t.ui_font_size(), 15.0);
            assert!(!t.font_spec(labonair_theme::FontRole::Editor).ligatures);
        });
    }
}
