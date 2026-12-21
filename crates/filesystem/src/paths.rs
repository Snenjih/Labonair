// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

use std::path::PathBuf;

/// Expand a leading `~` to the home directory.
pub fn expand_home(path: &str) -> Result<PathBuf, String> {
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

/// Base directory used when the platform directory cannot be resolved.
fn fallback_base(what: &str) -> PathBuf {
    tracing::warn!(
        what,
        "cannot resolve directory; falling back to the temp dir"
    );
    std::env::temp_dir()
}

pub fn config_dir() -> PathBuf {
    #[cfg(not(target_os = "windows"))]
    let base = dirs::home_dir()
        .unwrap_or_else(|| fallback_base("home"))
        .join(".config");
    #[cfg(target_os = "windows")]
    let base = dirs::config_dir().unwrap_or_else(|| fallback_base("config"));

    let dir = base.join("labonair");
    ensure_private(&dir);
    dir
}

pub fn data_dir() -> PathBuf {
    // Maps to ~/Library/Application Support on macOS, ~/.local/share on Linux,
    // %LOCALAPPDATA% on Windows — all browsable, none treated as app bundles.
    let base = dirs::data_local_dir().unwrap_or_else(|| fallback_base("local data"));
    let dir = base.join("Labonair");
    ensure_private(&dir);
    dir
}

/// The app's own directories hold credentials metadata, session state and
/// scrollback, so only this user may enter them. That makes the files inside
/// unreachable for other users whatever their own mode is.
fn ensure_private(dir: &std::path::Path) {
    if let Err(error) = labonair_util::fs::create_private_dir_all(dir) {
        tracing::warn!(%error, dir = %dir.display(), "cannot create a private app directory");
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn app_directories_are_private_and_a_broader_one_is_tightened() {
        let root = std::env::temp_dir().join(format!("labonair-paths-{}", std::process::id()));
        let dir = root.join("data");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        super::ensure_private(&dir);
        let tightened = std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
        let fresh = root.join("fresh");
        super::ensure_private(&fresh);
        let created = std::fs::metadata(&fresh).unwrap().permissions().mode() & 0o777;
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!((tightened, created), (0o700, 0o700));
    }
}
