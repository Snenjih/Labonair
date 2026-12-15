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
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn data_dir() -> PathBuf {
    // Maps to ~/Library/Application Support on macOS, ~/.local/share on Linux,
    // %LOCALAPPDATA% on Windows — all browsable, none treated as app bundles.
    let base = dirs::data_local_dir().unwrap_or_else(|| fallback_base("local data"));
    let dir = base.join("Labonair");
    let _ = std::fs::create_dir_all(&dir);
    dir
}
