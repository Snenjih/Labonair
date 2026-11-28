// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Bundled font assets and the installed-family catalog (ADR 0017).
//!
//! Inter (UI) ships as *static* Regular/Medium/SemiBold/Bold + italic
//! instances: GPUI's macOS text system selects faces, not variable-font
//! axes, so the former variable file rendered every weight as Regular.
//! JetBrains Mono is the editor/terminal default. The former IBM Plex
//! Sans/Lilex families stay bundled because GPUI's built-in fallback aliases
//! (`.ZedSans`, `.ZedMono`) resolve to them. There is no webview here, so
//! every family is embedded in the binary via [`include_bytes!`] and handed
//! to GPUI's text system by [`init_fonts`] at startup.
//!
//! All bundled files are SIL OFL 1.1 licensed — see `assets/fonts/`.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Arc;

use gpui::{App, Global};

pub use labonair_theme_tokens::{MONO_FONT_FAMILY, UI_FONT_FAMILY};

macro_rules! font {
    ($path:literal) => {
        include_bytes!(concat!("../assets/fonts/", $path)).as_slice()
    };
}

/// Every bundled font file, ready to pass to `TextSystem::add_fonts`.
pub fn embedded_fonts() -> Vec<Cow<'static, [u8]>> {
    [
        // UI default.
        font!("Inter-Regular.ttf"),
        font!("Inter-Medium.ttf"),
        font!("Inter-SemiBold.ttf"),
        font!("Inter-Bold.ttf"),
        font!("Inter-Italic.ttf"),
        font!("Inter-BoldItalic.ttf"),
        // Editor / terminal default.
        font!("JetBrainsMono-Regular.ttf"),
        font!("JetBrainsMono-Medium.ttf"),
        font!("JetBrainsMono-Bold.ttf"),
        font!("JetBrainsMono-Italic.ttf"),
        font!("JetBrainsMono-BoldItalic.ttf"),
        // GPUI's `.ZedSans` / `.ZedMono` fallback aliases.
        font!("IBMPlexSans-Regular.ttf"),
        font!("IBMPlexSans-Italic.ttf"),
        font!("IBMPlexSans-SemiBold.ttf"),
        font!("IBMPlexSans-SemiBoldItalic.ttf"),
        font!("Lilex-Regular.ttf"),
        font!("Lilex-Italic.ttf"),
        font!("Lilex-Bold.ttf"),
        font!("Lilex-BoldItalic.ttf"),
    ]
    .into_iter()
    .map(Cow::Borrowed)
    .collect()
}

/// The font families the text system can resolve: installed system families
/// plus the bundled ones. The single availability source for the typography
/// resolver and the Settings font picker.
#[derive(Clone, Debug, Default)]
pub struct FontCatalog {
    /// lowercase → canonical spelling.
    by_lowercase: BTreeMap<String, String>,
}

/// Names that are CSS generics or GPUI-internal aliases, never offered in the
/// picker (they stay *resolvable*, e.g. `.SystemUIFont`).
fn is_listable(name: &str) -> bool {
    !name.starts_with('.')
        && !matches!(
            name.to_ascii_lowercase().as_str(),
            "serif" | "sans-serif" | "monospace" | "cursive" | "fantasy" | "system-ui"
        )
}

impl FontCatalog {
    pub fn from_names(names: impl IntoIterator<Item = String>) -> Self {
        let mut by_lowercase = BTreeMap::new();
        for name in names {
            let name = name.trim().to_string();
            if !name.is_empty() {
                by_lowercase.entry(name.to_lowercase()).or_insert(name);
            }
        }
        Self { by_lowercase }
    }

    /// The canonical spelling of `name` if the text system can resolve it
    /// (case-insensitive).
    pub fn installed(&self, name: &str) -> Option<String> {
        self.by_lowercase.get(&name.trim().to_lowercase()).cloned()
    }

    /// Families to offer in a picker, sorted case-insensitively.
    pub fn families(&self) -> Vec<String> {
        self.by_lowercase
            .values()
            .filter(|name| is_listable(name))
            .cloned()
            .collect()
    }

    /// Scan the platform text system (bundled fonts must already be added).
    fn scan(cx: &App) -> Self {
        Self::from_names(cx.text_system().all_font_names())
    }
}

/// App-wide catalog, set by [`init_fonts`] / [`refresh_font_catalog`].
pub struct GlobalFontCatalog(pub Arc<FontCatalog>);

impl Global for GlobalFontCatalog {}

/// The shared font catalog, or `None` before [`init_fonts`] ran (headless
/// tests). Callers that resolve typography treat `None` as "everything
/// installed".
pub fn font_catalog(cx: &App) -> Option<Arc<FontCatalog>> {
    cx.try_global::<GlobalFontCatalog>().map(|g| g.0.clone())
}

/// Rescan installed fonts (e.g. after the user installed one) and publish the
/// new catalog.
pub fn refresh_font_catalog(cx: &mut App) {
    let catalog = Arc::new(FontCatalog::scan(cx));
    cx.set_global(GlobalFontCatalog(catalog));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// sfnt magic bytes for the bundled TrueType files.
    fn is_truetype(bytes: &[u8]) -> bool {
        matches!(
            bytes.get(0..4),
            Some([0x00, 0x01, 0x00, 0x00]) | Some(b"true")
        )
    }

    #[test]
    fn all_embedded_fonts_are_valid_truetype() {
        let fonts = embedded_fonts();
        assert_eq!(fonts.len(), 19);
        for font in &fonts {
            assert!(font.len() > 10_000, "font asset suspiciously small");
            assert!(is_truetype(font), "font asset is not a TrueType sfnt");
        }
    }

    #[test]
    fn family_names_are_stable() {
        assert_eq!(UI_FONT_FAMILY, "Inter");
        assert_eq!(MONO_FONT_FAMILY, "JetBrains Mono");
    }

    #[test]
    fn catalog_matches_case_insensitively_and_hides_internal_names() {
        let catalog = FontCatalog::from_names(
            [
                "Menlo",
                "Inter",
                ".SystemUIFont",
                "monospace",
                "fira code",
                "Fira Code",
            ]
            .map(String::from),
        );
        assert_eq!(catalog.installed("MENLO").as_deref(), Some("Menlo"));
        assert_eq!(
            catalog.installed(".SystemUIFont").as_deref(),
            Some(".SystemUIFont")
        );
        assert_eq!(catalog.installed("Nope"), None);
        // First spelling wins; internal and generic names are not listed.
        assert_eq!(catalog.families(), ["fira code", "Inter", "Menlo"]);
    }
}
