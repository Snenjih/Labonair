// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! File operations on the user's own themes: every custom theme is one JSON
//! family document in the themes folder, and its file stem is its id.

use std::path::{Path, PathBuf};

use labonair_theme::{ThemeFamilyContent, ThemeRegistry};

/// The id (file stem) a theme named `name` gets, unused in `dir`.
fn free_stem(dir: &Path, name: &str) -> String {
    let base: String = name
        .trim()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let base = if base.trim_matches('_').is_empty() || ThemeRegistry::is_builtin_id(&base) {
        "theme".to_string()
    } else {
        base
    };
    let mut stem = base.clone();
    let mut n = 2;
    while ThemeRegistry::is_builtin_id(&stem) || dir.join(format!("{stem}.json")).exists() {
        stem = format!("{base}_{n}");
        n += 1;
    }
    stem
}

/// A display name for a new family, unused by the names in `taken`.
pub(crate) fn free_name(taken: &[String], wanted: &str) -> String {
    let mut name = wanted.to_string();
    let mut n = 2;
    while taken.iter().any(|t| t.eq_ignore_ascii_case(&name)) {
        name = format!("{wanted} {n}");
        n += 1;
    }
    name
}

/// Write `family` as a new custom theme named `name`; returns its path.
pub(crate) fn create(
    dir: &Path,
    name: &str,
    mut family: ThemeFamilyContent,
) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("could not create {}: {e}", dir.display()))?;
    family.name = name.to_string();
    family.author = None;
    let path = dir.join(format!("{}.json", free_stem(dir, name)));
    std::fs::write(&path, family.to_json()?)
        .map_err(|e| format!("could not write {}: {e}", path.display()))?;
    Ok(path)
}

/// Rename the family stored at `path`; the file (and so the id) stays.
pub(crate) fn rename(path: &Path, name: &str) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("a theme needs a name".to_string());
    }
    let raw = std::fs::read_to_string(path)
        .map_err(|e| format!("could not read {}: {e}", path.display()))?;
    let mut family = ThemeFamilyContent::from_json(&raw)?;
    family.name = name.to_string();
    std::fs::write(path, family.to_json()?)
        .map_err(|e| format!("could not write {}: {e}", path.display()))
}

/// Delete the custom theme file at `path`.
pub(crate) fn delete(path: &Path) -> Result<(), String> {
    std::fs::remove_file(path).map_err(|e| format!("could not delete {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use labonair_theme::Theme;

    fn temp_dir() -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("labonair-custom-themes-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn family(name: &str) -> ThemeFamilyContent {
        ThemeFamilyContent::from_themes(name, &Theme::light(), &Theme::dark())
    }

    #[test]
    fn created_themes_get_unique_files_and_reload_as_valid_families() {
        let dir = temp_dir();
        let a = create(&dir, "My Theme", family("x")).unwrap();
        let b = create(&dir, "My Theme", family("x")).unwrap();
        assert_ne!(a, b);
        let raw = std::fs::read_to_string(&a).unwrap();
        let parsed = ThemeFamilyContent::from_json(&raw).unwrap();
        assert_eq!(parsed.name, "My Theme");
        assert!(parsed.validate().is_ok());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn rename_keeps_the_file_and_delete_removes_it() {
        let dir = temp_dir();
        let path = create(&dir, "Old", family("x")).unwrap();
        rename(&path, "  New  ").unwrap();
        let raw = std::fs::read_to_string(&path).unwrap();
        assert_eq!(ThemeFamilyContent::from_json(&raw).unwrap().name, "New");
        assert!(rename(&path, "   ").is_err());
        delete(&path).unwrap();
        assert!(!path.exists());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn free_name_skips_taken_names_case_insensitively() {
        let taken = vec!["Copy".to_string(), "copy 2".to_string()];
        assert_eq!(free_name(&taken, "Copy"), "Copy 3");
        assert_eq!(free_name(&taken, "Other"), "Other");
    }

    #[test]
    fn the_builtin_id_is_never_a_file_stem() {
        let dir = temp_dir();
        assert_ne!(free_stem(&dir, "default"), "default");
        assert_ne!(free_stem(&dir, "///"), "");
        std::fs::remove_dir_all(dir).ok();
    }
}
