// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

// Same semantics as the async commands below, minus the `spawn_blocking`
// wrapper; the GPUI explorer runs these on `cx.background_executor().spawn`.

/// Creates a new empty file. Fails if the file already exists.
pub fn create_file_sync(path: &str) -> Result<(), String> {
    let p = super::paths::expand_home(path)?;
    if p.exists() {
        return Err(format!("already exists: {}", p.display()));
    }
    std::fs::write(&p, "").map_err(|e| e.to_string())
}

/// Creates a new directory (and parents as needed). Fails if it already exists.
pub fn create_dir_sync(path: &str) -> Result<(), String> {
    let p = super::paths::expand_home(path)?;
    if p.exists() {
        return Err(format!("already exists: {}", p.display()));
    }
    std::fs::create_dir_all(&p).map_err(|e| e.to_string())
}

/// Renames (or moves) a path. Refuses to overwrite an existing target.
pub fn rename_sync(from: &str, to: &str) -> Result<(), String> {
    let from_p = super::paths::expand_home(from)?;
    let to_p = super::paths::expand_home(to)?;
    if !from_p.exists() {
        return Err(format!("not found: {}", from_p.display()));
    }
    if to_p.exists() {
        return Err(format!("already exists: {}", to_p.display()));
    }
    std::fs::rename(&from_p, &to_p).map_err(|e| e.to_string())
}

/// Moves `src` into the directory `dest_dir` (a plain filesystem rename, which
/// also relocates across directories). Refuses to overwrite an existing target,
/// to move a path onto its own parent (no-op), or to move a directory into
/// itself or one of its own descendants. Returns the final path.
///
/// Move a file or directory (drag and drop).
pub fn move_into_sync(src: &str, dest_dir: &str) -> Result<String, String> {
    let src_p = super::paths::expand_home(src)?;
    let dest_p = super::paths::expand_home(dest_dir)?;
    if !src_p.exists() {
        return Err(format!("not found: {}", src_p.display()));
    }
    if !dest_p.is_dir() {
        return Err(format!(
            "destination is not a directory: {}",
            dest_p.display()
        ));
    }
    if src_p.parent() == Some(dest_p.as_path()) {
        return Err("already in that folder".to_string());
    }
    if dest_p == src_p || dest_p.starts_with(&src_p) {
        return Err("cannot move a folder into itself".to_string());
    }
    let name = src_p
        .file_name()
        .ok_or_else(|| format!("no filename: {}", src_p.display()))?;
    let target = dest_p.join(name);
    if target.exists() {
        return Err(format!("already exists: {}", target.display()));
    }
    std::fs::rename(&src_p, &target).map_err(|e| e.to_string())?;
    Ok(target.to_string_lossy().into_owned())
}

/// Copy files or directories into `dest_dir` (the explorer's paste). Blocking.
pub fn copy_into_sync(src_paths: &[String], dest_dir: &str) -> Result<Vec<String>, String> {
    let dest = super::paths::expand_home(dest_dir)?;
    if !dest.is_dir() {
        return Err(format!(
            "destination is not a directory: {}",
            dest.display()
        ));
    }
    let mut results = Vec::new();
    for src_str in src_paths {
        let src = super::paths::expand_home(src_str)?;
        if !src.exists() {
            return Err(format!("source not found: {}", src.display()));
        }
        let name = src
            .file_name()
            .ok_or_else(|| format!("no filename: {}", src.display()))?
            .to_string_lossy()
            .to_string();
        let dest_path = resolve_conflict_path(&dest, &name);
        if src.is_dir() {
            copy_dir_recursive(&src, &dest_path)?;
        } else {
            std::fs::copy(&src, &dest_path).map_err(|e| format!("copy failed: {e}"))?;
        }
        results.push(dest_path.to_string_lossy().into_owned());
    }
    Ok(results)
}

/// Copies a file or directory to the exact path `to`. Refuses to overwrite.
pub fn copy_to_sync(from: &str, to: &str) -> Result<(), String> {
    let from_p = super::paths::expand_home(from)?;
    let to_p = super::paths::expand_home(to)?;
    if !from_p.exists() {
        return Err(format!("not found: {}", from_p.display()));
    }
    if to_p.exists() {
        return Err(format!("already exists: {}", to_p.display()));
    }
    if from_p.is_dir() {
        if to_p.starts_with(&from_p) {
            return Err("cannot copy a folder into itself".to_string());
        }
        copy_dir_recursive(&from_p, &to_p)
    } else {
        std::fs::copy(&from_p, &to_p)
            .map(|_| ())
            .map_err(|e| format!("copy failed: {e}"))
    }
}

/// Deletes a file or directory (recursively for dirs).
pub fn delete_sync(path: &str) -> Result<(), String> {
    let p = super::paths::expand_home(path)?;
    let meta = std::fs::symlink_metadata(&p).map_err(|e| e.to_string())?;
    let result = if meta.is_dir() {
        std::fs::remove_dir_all(&p)
    } else {
        std::fs::remove_file(&p)
    };
    result.map_err(|e| e.to_string())
}

/// Creates a new empty file. Fails if the file already exists.
pub async fn fs_create_file(path: String) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        let p = super::paths::expand_home(&path)?;
        if p.exists() {
            return Err(format!("already exists: {}", p.display()));
        }
        std::fs::write(&p, "").map_err(|e| {
            tracing::debug!("fs_create_file({}) failed: {e}", p.display());
            e.to_string()
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Creates a new directory. Fails if the directory already exists.
/// Parents are created as needed — matches the common "new folder" UX
/// where typing "a/b/c" creates the full chain.
pub async fn fs_create_dir(path: String) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        let p = super::paths::expand_home(&path)?;
        if p.exists() {
            return Err(format!("already exists: {}", p.display()));
        }
        std::fs::create_dir_all(&p).map_err(|e| {
            tracing::debug!("fs_create_dir({}) failed: {e}", p.display());
            e.to_string()
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Renames (or moves) a path. Refuses to overwrite an existing target.
pub async fn fs_rename(from: String, to: String) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        let from_p = super::paths::expand_home(&from)?;
        let to_p = super::paths::expand_home(&to)?;
        if !from_p.exists() {
            return Err(format!("not found: {}", from_p.display()));
        }
        if to_p.exists() {
            return Err(format!("already exists: {}", to_p.display()));
        }
        std::fs::rename(&from_p, &to_p).map_err(|e| {
            tracing::debug!(
                "fs_rename({} -> {}) failed: {e}",
                from_p.display(),
                to_p.display()
            );
            e.to_string()
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

fn resolve_conflict_path(dest_dir: &std::path::Path, name: &str) -> std::path::PathBuf {
    let candidate = dest_dir.join(name);
    if !candidate.exists() {
        return candidate;
    }
    let stem = std::path::Path::new(name)
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string();
    let ext = std::path::Path::new(name)
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    for i in 1..=99u32 {
        let candidate = dest_dir.join(format!("{stem} ({i}){ext}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    dest_dir.join(format!("{stem} (99){ext}"))
}

fn copy_dir_recursive(src: &std::path::Path, dest: &std::path::Path) -> Result<(), String> {
    std::fs::create_dir_all(dest).map_err(|e| e.to_string())?;
    for entry in std::fs::read_dir(src).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let ty = entry.file_type().map_err(|e| e.to_string())?;
        let dest_child = dest.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_recursive(&entry.path(), &dest_child)?;
        } else {
            std::fs::copy(entry.path(), &dest_child).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// Deletes a file or directory (recursively for dirs). Callers are
/// responsible for confirming destructive operations with the user.
pub async fn fs_delete(path: String) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        let p = super::paths::expand_home(&path)?;
        let meta = std::fs::symlink_metadata(&p).map_err(|e| {
            tracing::debug!("fs_delete stat({}) failed: {e}", p.display());
            e.to_string()
        })?;

        let result = if meta.is_dir() {
            std::fs::remove_dir_all(&p)
        } else {
            std::fs::remove_file(&p)
        };

        result.map_err(|e| {
            tracing::warn!("fs_delete({}) failed: {e}", p.display());
            e.to_string()
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn scratch_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "labonair-mutate-{tag}-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn create_rename_delete_roundtrip() {
        let dir = scratch_dir("crd");
        let file = dir.join("a.txt");
        create_file_sync(file.to_str().unwrap()).unwrap();
        assert!(file.is_file());
        assert!(create_file_sync(file.to_str().unwrap()).is_err());

        let sub = dir.join("nested/deep");
        create_dir_sync(sub.to_str().unwrap()).unwrap();
        assert!(sub.is_dir());

        let renamed = dir.join("b.txt");
        rename_sync(file.to_str().unwrap(), renamed.to_str().unwrap()).unwrap();
        assert!(!file.exists() && renamed.is_file());
        create_file_sync(file.to_str().unwrap()).unwrap();
        assert!(rename_sync(renamed.to_str().unwrap(), file.to_str().unwrap()).is_err());

        delete_sync(renamed.to_str().unwrap()).unwrap();
        assert!(!renamed.exists());
        delete_sync(dir.join("nested").to_str().unwrap()).unwrap();
        assert!(!dir.join("nested").exists());

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn move_into_moves_and_guards() {
        let dir = scratch_dir("mv");
        let a = dir.join("a");
        let b = dir.join("b");
        create_dir_sync(a.to_str().unwrap()).unwrap();
        create_dir_sync(b.to_str().unwrap()).unwrap();
        let f = a.join("x.txt");
        create_file_sync(f.to_str().unwrap()).unwrap();

        let moved = move_into_sync(f.to_str().unwrap(), b.to_str().unwrap()).unwrap();
        assert_eq!(moved, b.join("x.txt").to_string_lossy());
        assert!(!f.exists() && b.join("x.txt").is_file());

        // Conflict: a second file with the same name can't overwrite.
        let f2 = a.join("x.txt");
        create_file_sync(f2.to_str().unwrap()).unwrap();
        assert!(move_into_sync(f2.to_str().unwrap(), b.to_str().unwrap()).is_err());

        // Moving a folder into itself / a descendant is refused.
        let sub = b.join("sub");
        create_dir_sync(sub.to_str().unwrap()).unwrap();
        assert!(move_into_sync(b.to_str().unwrap(), sub.to_str().unwrap()).is_err());
        // No-op move into the current parent is refused.
        assert!(move_into_sync(f2.to_str().unwrap(), a.to_str().unwrap()).is_err());
        // Missing destination.
        assert!(move_into_sync(f2.to_str().unwrap(), dir.join("nope").to_str().unwrap()).is_err());

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn copy_into_sync_resolves_name_conflicts() {
        let dir = scratch_dir("cp");
        let src = dir.join("src");
        let dst = dir.join("dst");
        create_dir_sync(src.to_str().unwrap()).unwrap();
        create_dir_sync(dst.to_str().unwrap()).unwrap();
        let f = src.join("note.txt");
        create_file_sync(f.to_str().unwrap()).unwrap();

        let r1 =
            copy_into_sync(&[f.to_string_lossy().into_owned()], dst.to_str().unwrap()).unwrap();
        assert_eq!(r1[0], dst.join("note.txt").to_string_lossy());
        let r2 =
            copy_into_sync(&[f.to_string_lossy().into_owned()], dst.to_str().unwrap()).unwrap();
        assert_eq!(r2[0], dst.join("note (1).txt").to_string_lossy());
        assert!(f.is_file(), "copy leaves the source in place");

        assert!(copy_into_sync(&["/no/such/thing".into()], dst.to_str().unwrap()).is_err());

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn delete_missing_is_err_not_panic() {
        assert!(delete_sync("/tmp/labonair-mutate-nope-xyz-123").is_err());
    }

    #[test]
    fn copy_to_copies_trees_and_refuses_existing_or_self_targets() {
        let dir = scratch_dir("copy-to");
        let src = dir.join("a");
        std::fs::create_dir_all(src.join("sub")).unwrap();
        std::fs::write(src.join("sub/f"), "x").unwrap();
        let dest = dir.join("b");
        copy_to_sync(src.to_str().unwrap(), dest.to_str().unwrap()).unwrap();
        assert_eq!(std::fs::read_to_string(dest.join("sub/f")).unwrap(), "x");
        assert!(copy_to_sync(src.to_str().unwrap(), dest.to_str().unwrap()).is_err());
        let inside = src.join("sub/c");
        assert!(copy_to_sync(src.to_str().unwrap(), inside.to_str().unwrap()).is_err());
    }
}
