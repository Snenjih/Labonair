// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Bundled static assets (icon SVGs) and the [`gpui::AssetSource`] that serves
//! them.
//!
//! Bundled icons live under `crates/shell/assets/icons/`, with license and
//! attribution notices alongside the relevant assets.
//! `labonair_theme::icon_theme` maps file names to the bundled
//! file-icon assets. The whole tree is embedded with `rust-embed` so the list
//! never has to be maintained by hand.

use std::borrow::Cow;

use gpui::{AssetSource, Result, SharedString};
use rust_embed::RustEmbed;

/// Every file under `crates/shell/assets/`, embedded at compile time. Keys are
/// relative to that directory (e.g. `icons/file_code.svg`,
/// `icons/file_icons/rust.svg`, `icons/material_icon_theme/rust.svg`).
#[derive(RustEmbed)]
#[folder = "assets/"]
#[include = "icons/*"]
#[include = "brand/*"]
#[include = "categories/*"]
#[include = "tabs/*"]
#[include = "icons/file_icons/*"]
#[include = "icons/material_icon_theme/*"]
pub struct EmbeddedAssets;

/// Serves bundled assets to GPUI's `svg()`, `svg_artwork()` and `img()` elements
/// and to `gpui-component`.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(EmbeddedAssets::get(path).map(|f| f.data))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let prefix = path.trim_end_matches('/');
        Ok(EmbeddedAssets::iter()
            .filter(|p| {
                prefix.is_empty()
                    || p.as_ref() == prefix
                    || p.strip_prefix(prefix)
                        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
            })
            .map(|p| SharedString::from(p.into_owned()))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embeds_the_full_icon_set() {
        let n = EmbeddedAssets::iter()
            .filter(|p| p.starts_with("icons/"))
            .count();
        assert!(n > 350, "expected the full vendored icon set, got {n}");
        let material_svg_count = EmbeddedAssets::iter()
            .filter(|p| p.starts_with("icons/material_icon_theme/") && p.ends_with(".svg"))
            .count();
        assert!(
            material_svg_count >= 1192,
            "expected the complete Material Icon Theme SVG set, got {material_svg_count}"
        );
        assert!(Assets.load("icons/file_code.svg").unwrap().is_some());
        assert!(Assets.load("icons/file_icons/rust.svg").unwrap().is_some());
    }

    /// Cross-crate invariant: every `labonair_ui_kit::IconName` variant resolves
    /// to a bundled SVG. (The enum lives in `labonair-ui-kit`; the SVG bundle
    /// lives here.)
    #[test]
    fn every_icon_variant_has_an_asset() {
        for icon in labonair_ui_kit::IconName::ALL {
            assert!(
                Assets.load(icon.path()).unwrap().is_some(),
                "missing asset for {icon:?} ({})",
                icon.path()
            );
        }
    }

    #[test]
    fn every_category_icon_has_an_asset() {
        for icon in labonair_ui_kit::CategoryIcon::ALL {
            assert!(Assets.load(icon.path()).unwrap().is_some(), "{icon:?}");
        }
    }

    #[test]
    fn tab_icon_rules_and_assets_match_exactly() {
        let used: std::collections::HashSet<&str> =
            labonair_workspace::tab_icons::TabIconRegistry::builtin()
                .rules()
                .iter()
                .flat_map(|r| r.art.icons().iter().map(|i| i.path()))
                .collect();
        for path in &used {
            assert!(Assets.load(path).unwrap().is_some(), "missing {path}");
        }
        for p in EmbeddedAssets::iter().filter(|p| p.starts_with("tabs/")) {
            assert!(used.contains(p.as_ref()), "tab icon without a rule: {p}");
        }
    }

    #[test]
    fn every_tab_icon_uses_a_24px_view_box() {
        for path in EmbeddedAssets::iter().filter(|path| path.starts_with("tabs/")) {
            let data = Assets.load(path.as_ref()).unwrap().unwrap();
            let svg = std::str::from_utf8(&data).expect("tab icon is UTF-8");
            assert!(
                svg.contains("viewBox=\"0 0 24 24\""),
                "tab icon does not use a 24 px viewBox: {path}"
            );
        }
    }

    /// No dangling UI SVG: every top-level `icons/*.svg` maps back to an
    /// `IconName` variant; nested icon-theme assets are excluded.
    #[test]
    fn no_dangling_ui_icon() {
        for p in EmbeddedAssets::iter() {
            let p = p.as_ref();
            let Some(name) = p.strip_prefix("icons/").filter(|n| n.ends_with(".svg")) else {
                continue;
            };
            if name.contains('/') {
                continue; // nested file/folder icon-theme assets
            }
            let stem = name.trim_end_matches(".svg");
            assert!(
                labonair_ui_kit::IconName::from_glyph_id(stem).is_some(),
                "dangling icon SVG with no IconName variant: {p}"
            );
        }
    }

    /// Every file-icon path referenced by each built-in icon theme resolves to
    /// a bundled SVG.
    #[test]
    fn builtin_icon_theme_paths_all_resolve() {
        let registry = labonair_theme::IconThemeRegistry::builtin();
        for meta in registry.list() {
            let theme = registry.get(&meta.id).unwrap();
            let mut paths: Vec<&str> = theme.file_icons.values().map(|d| d.path.as_str()).collect();
            paths.push(theme.directory.collapsed.as_str());
            paths.push(theme.directory.expanded.as_str());
            paths.push(theme.chevron.collapsed.as_str());
            paths.push(theme.chevron.expanded.as_str());
            paths.extend(
                theme
                    .named_directory_icons
                    .values()
                    .flat_map(|icons| [icons.collapsed.as_str(), icons.expanded.as_str()]),
            );
            for path in paths {
                assert!(
                    Assets.load(path).unwrap().is_some(),
                    "built-in icon theme {} references a missing asset: {path}",
                    meta.name
                );
            }
        }
    }
}
