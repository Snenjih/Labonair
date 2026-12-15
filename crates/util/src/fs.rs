use std::io;
use std::path::Path;

/// Whether `name` is a single path component that cannot leave the directory
/// it is joined onto. Required for every name received from a remote peer.
pub fn is_safe_component(name: &str) -> bool {
    !matches!(name, "" | "." | "..") && !name.contains(['/', '\0'])
}

/// Write `bytes` to `path` via a temp file in the same directory, then rename
/// over the target. `mode` applies to the new file on unix (ignored elsewhere);
/// without it an existing target keeps its permissions. A symlinked target is
/// written through. The parent directory must already exist.
pub fn atomic_write(path: &Path, bytes: &[u8], mode: Option<u32>) -> io::Result<()> {
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let path = resolved.as_path();
    let keep = match mode {
        Some(_) => None,
        None => std::fs::metadata(path).ok().map(|m| m.permissions()),
    };
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no file name"))?;
    let mut tmp_name = name.to_os_string();
    tmp_name.push(format!(
        ".{}.{}.tmp",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let tmp = path.with_file_name(tmp_name);

    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    if let Some(mode) = mode {
        std::os::unix::fs::OpenOptionsExt::mode(&mut opts, mode);
    }
    #[cfg(not(unix))]
    let _ = mode;

    let result = (|| {
        let mut file = opts.open(&tmp)?;
        file.write_all(bytes)?;
        if let Some(permissions) = keep {
            file.set_permissions(permissions)?;
        }
        file.sync_all()?;
        drop(file);
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// `create_dir_all` with mode 0700 on unix; an existing leaf directory with
/// broader permissions is tightened to 0700. On non-unix this is plain
/// `create_dir_all`.
pub fn create_private_dir_all(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(path)?;
        if std::fs::metadata(path)?.mode() & 0o077 != 0 {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
        }
        Ok(())
    }
    #[cfg(not(unix))]
    std::fs::create_dir_all(path)
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "labonair-util-{tag}-{}-{}",
            std::process::id(),
            crate::time::now_millis()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn mode(p: &Path) -> u32 {
        std::fs::metadata(p).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn safe_component_rejects_escapes() {
        for bad in ["", ".", "..", "../x", "a/b", "/etc", "a\0b"] {
            assert!(!is_safe_component(bad), "{bad:?}");
        }
        for good in ["a", ".zshenv", "..a", "a b"] {
            assert!(is_safe_component(good), "{good:?}");
        }
    }

    #[test]
    fn atomic_write_replaces_and_sets_mode() {
        let dir = scratch("aw");
        let file = dir.join("f.txt");
        atomic_write(&file, b"one", Some(0o600)).unwrap();
        atomic_write(&file, b"two", Some(0o600)).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"two");
        assert_eq!(mode(&file), 0o600);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn atomic_write_keeps_permissions_and_symlinks() {
        let dir = scratch("aw-link");
        let real = dir.join("real");
        std::fs::write(&real, "one").unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o640)).unwrap();
        let link = dir.join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        atomic_write(&link, b"two", None).unwrap();
        assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(std::fs::read(&real).unwrap(), b"two");
        assert_eq!(mode(&real), 0o640);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn atomic_write_missing_parent_errors_cleanly() {
        let dir = scratch("aw-missing");
        assert!(atomic_write(&dir.join("nope/f"), b"x", None).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn private_dir_created_and_tightened() {
        let root = scratch("pd");
        let nested = root.join("a/b");
        create_private_dir_all(&nested).unwrap();
        assert_eq!(mode(&nested), 0o700);

        let existing = root.join("c");
        std::fs::create_dir(&existing).unwrap();
        std::fs::set_permissions(&existing, std::fs::Permissions::from_mode(0o755)).unwrap();
        create_private_dir_all(&existing).unwrap();
        assert_eq!(mode(&existing), 0o700);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
