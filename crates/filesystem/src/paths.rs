// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub(crate) fn expand_home(path: &str) -> Result<PathBuf, String> {
    if path == "~" {
        dirs::home_dir().ok_or("could not determine home directory".to_string())
    } else if let Some(stripped) = path.strip_prefix("~/") {
        let mut home = dirs::home_dir().ok_or("could not determine home directory".to_string())?;
        home.push(stripped);
        Ok(home)
    } else {
        Ok(PathBuf::from(path))
    }
}

pub fn config_dir() -> PathBuf {
    #[cfg(not(target_os = "windows"))]
    let base = dirs::home_dir()
        .expect("cannot resolve home dir")
        .join(".config");
    #[cfg(target_os = "windows")]
    let base = dirs::config_dir().expect("cannot resolve config dir");

    let dir = base.join("labonair");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn data_dir() -> PathBuf {
    // Maps to ~/Library/Application Support on macOS, ~/.local/share on Linux,
    // %LOCALAPPDATA% on Windows — all browsable, none treated as app bundles.
    let base = dirs::data_local_dir().expect("cannot resolve local data dir");
    let dir = base.join("Labonair");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn get_storage_paths() -> serde_json::Value {
    serde_json::json!({
        "config": config_dir().to_string_lossy(),
        "data":   data_dir().to_string_lossy(),
    })
}

/// Result of [`migrate_legacy_data_dir`] (ADR 0022).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MigrationOutcome {
    /// No legacy `labonair` directory exists.
    NothingToDo,
    /// `labonair` and `Labonair` are the same directory (case-insensitive FS).
    SameDirectory,
    /// The legacy directory was moved or merged into the target.
    Migrated {
        /// Entries moved into the target.
        moved: usize,
        /// Entries left in the legacy dir because the target already had one.
        conflicts: Vec<PathBuf>,
    },
}

/// Fold the legacy `<data_local_dir>/labonair` into `<data_local_dir>/Labonair`.
/// Must run before [`data_dir`] is first used (which creates the target).
pub fn migrate_legacy_data_dir() -> io::Result<MigrationOutcome> {
    let base = dirs::data_local_dir()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "cannot resolve local data dir"))?;
    migrate_legacy_data_dir_in(&base)
}

/// [`migrate_legacy_data_dir`] with an explicit parent directory.
pub fn migrate_legacy_data_dir_in(base: &Path) -> io::Result<MigrationOutcome> {
    migrate_dirs(&base.join("labonair"), &base.join("Labonair"))
}

fn migrate_dirs(legacy: &Path, target: &Path) -> io::Result<MigrationOutcome> {
    let legacy_meta = match fs::symlink_metadata(legacy) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(MigrationOutcome::NothingToDo),
        Err(e) => return Err(e),
    };
    if !legacy_meta.is_dir() && !legacy_meta.file_type().is_symlink() {
        return Ok(MigrationOutcome::NothingToDo);
    }
    match (fs::metadata(legacy), fs::metadata(target)) {
        (Ok(l), Ok(t)) if same_file(&l, &t) => return Ok(MigrationOutcome::SameDirectory),
        (Err(e), _) if e.kind() == io::ErrorKind::NotFound => {
            return Ok(MigrationOutcome::NothingToDo)
        }
        (Err(e), _) => return Err(e),
        (_, Err(e)) if e.kind() == io::ErrorKind::NotFound => {
            match fs::rename(legacy, target) {
                Ok(()) => {
                    return Ok(MigrationOutcome::Migrated {
                        moved: 1,
                        conflicts: Vec::new(),
                    })
                }
                // A concurrent instance won the race; fall through to merge.
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    return Ok(MigrationOutcome::NothingToDo)
                }
                Err(_) if target.exists() => {}
                Err(e) => return Err(e),
            }
        }
        (_, Err(e)) => return Err(e),
        _ => {}
    }
    let mut moved = 0;
    let mut conflicts = Vec::new();
    merge_dir(legacy, target, &mut moved, &mut conflicts)?;
    match fs::remove_dir(legacy) {
        Ok(()) => {}
        // Not empty (conflicts kept) or already gone.
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(_) if !conflicts.is_empty() => {}
        Err(e) => return Err(e),
    }
    Ok(MigrationOutcome::Migrated { moved, conflicts })
}

#[cfg(unix)]
fn same_file(a: &fs::Metadata, b: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    a.dev() == b.dev() && a.ino() == b.ino()
}

#[cfg(not(unix))]
fn same_file(_: &fs::Metadata, _: &fs::Metadata) -> bool {
    // ponytail: Windows paths are case-insensitive too but have no cheap inode
    // compare; the legacy/target names differ there (APPDATA vs LOCALAPPDATA).
    false
}

fn merge_dir(
    src: &Path,
    dst: &Path,
    moved: &mut usize,
    conflicts: &mut Vec<PathBuf>,
) -> io::Result<()> {
    let entries = match fs::read_dir(src) {
        Ok(e) => e,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    for entry in entries {
        let entry = match entry {
            Ok(e) => e,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        let from = entry.path();
        let to = dst.join(entry.file_name());
        let from_is_dir = fs::symlink_metadata(&from)
            .map(|m| m.is_dir())
            .unwrap_or(false);
        match fs::symlink_metadata(&to) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => match fs::rename(&from, &to) {
                Ok(()) => *moved += 1,
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            },
            Err(e) => return Err(e),
            Ok(t) if t.is_dir() && from_is_dir => {
                merge_dir(&from, &to, moved, conflicts)?;
                // Remove the source dir only if the merge drained it.
                let _ = fs::remove_dir(&from);
            }
            Ok(_) => conflicts.push(from),
        }
    }
    Ok(())
}

#[cfg(all(test, unix))]
mod migration_tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    static N: AtomicU32 = AtomicU32::new(0);

    fn temp_base() -> PathBuf {
        let p = std::env::temp_dir().join(format!(
            "labonair-mig-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p
    }

    fn write(p: &Path, s: &str) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, s).unwrap();
    }

    #[test]
    fn nothing_to_do_without_legacy() {
        let b = temp_base();
        assert_eq!(
            migrate_dirs(&b.join("old"), &b.join("new")).unwrap(),
            MigrationOutcome::NothingToDo
        );
    }

    #[test]
    fn real_names_never_lose_data() {
        // SameDirectory on case-insensitive FS, NothingToDo on case-sensitive.
        let b = temp_base();
        write(&b.join("Labonair/a.json"), "a");
        let out = migrate_legacy_data_dir_in(&b).unwrap();
        assert!(matches!(
            out,
            MigrationOutcome::SameDirectory | MigrationOutcome::NothingToDo
        ));
        assert_eq!(fs::read_to_string(b.join("Labonair/a.json")).unwrap(), "a");
    }

    #[test]
    fn same_directory_is_untouched() {
        let b = temp_base();
        write(&b.join("new/a.json"), "a");
        std::os::unix::fs::symlink(b.join("new"), b.join("old")).unwrap();
        assert_eq!(
            migrate_dirs(&b.join("old"), &b.join("new")).unwrap(),
            MigrationOutcome::SameDirectory
        );
        assert_eq!(fs::read_to_string(b.join("new/a.json")).unwrap(), "a");
        assert!(fs::symlink_metadata(b.join("old")).is_ok());
    }

    #[test]
    fn renames_whole_dir_when_target_missing() {
        let b = temp_base();
        write(&b.join("old/a.json"), "a");
        let out = migrate_dirs(&b.join("old"), &b.join("new")).unwrap();
        assert!(matches!(out, MigrationOutcome::Migrated { .. }));
        assert_eq!(fs::read_to_string(b.join("new/a.json")).unwrap(), "a");
        assert!(!b.join("old").exists());
    }

    #[test]
    fn merge_keeps_conflicts_and_legacy() {
        let b = temp_base();
        write(&b.join("old/a.json"), "old");
        write(&b.join("old/b.json"), "b");
        write(&b.join("new/a.json"), "new");
        let out = migrate_dirs(&b.join("old"), &b.join("new")).unwrap();
        assert_eq!(
            out,
            MigrationOutcome::Migrated {
                moved: 1,
                conflicts: vec![b.join("old/a.json")]
            }
        );
        assert_eq!(fs::read_to_string(b.join("new/a.json")).unwrap(), "new");
        assert_eq!(fs::read_to_string(b.join("new/b.json")).unwrap(), "b");
        assert_eq!(fs::read_to_string(b.join("old/a.json")).unwrap(), "old");
    }

    #[test]
    fn merge_drains_and_removes_legacy() {
        let b = temp_base();
        write(&b.join("old/a.json"), "a");
        write(&b.join("new/b.json"), "b");
        let out = migrate_dirs(&b.join("old"), &b.join("new")).unwrap();
        assert_eq!(
            out,
            MigrationOutcome::Migrated {
                moved: 1,
                conflicts: vec![]
            }
        );
        assert!(!b.join("old").exists());
        assert!(b.join("new/a.json").exists() && b.join("new/b.json").exists());
    }

    #[test]
    fn second_run_is_idempotent() {
        let b = temp_base();
        write(&b.join("old/a.json"), "a");
        write(&b.join("new/b.json"), "b");
        migrate_dirs(&b.join("old"), &b.join("new")).unwrap();
        assert_eq!(
            migrate_dirs(&b.join("old"), &b.join("new")).unwrap(),
            MigrationOutcome::NothingToDo
        );
    }

    #[test]
    fn nested_dirs_merge() {
        let b = temp_base();
        write(&b.join("old/host/bin/x"), "x");
        write(&b.join("old/host/c"), "c");
        write(&b.join("new/host/bin/y"), "y");
        let out = migrate_dirs(&b.join("old"), &b.join("new")).unwrap();
        assert_eq!(
            out,
            MigrationOutcome::Migrated {
                moved: 2,
                conflicts: vec![]
            }
        );
        for f in ["host/bin/x", "host/bin/y", "host/c"] {
            assert!(b.join("new").join(f).exists(), "{f}");
        }
        assert!(!b.join("old").exists());
    }
}
