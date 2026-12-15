// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Locating and starting the Labonair app from the bundled CLI executable.

use std::path::{Path, PathBuf};
use std::process::Command;

/// Name of the GUI executable next to the CLI executable.
const APP_EXECUTABLE: &str = "labonair";

/// What the CLI found around its own executable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppLocation {
    /// `Labonair.app` that contains this CLI executable.
    Bundle(PathBuf),
    /// Unbundled GUI executable in the same directory (development builds).
    Sibling(PathBuf),
}

/// Finds the app belonging to the CLI executable at `cli_exe`.
pub fn locate_app(cli_exe: &Path) -> Option<AppLocation> {
    if let Some(bundle) = cli_exe
        .ancestors()
        .find(|path| path.extension().is_some_and(|ext| ext == "app"))
    {
        return Some(AppLocation::Bundle(bundle.to_owned()));
    }
    let sibling = cli_exe.parent()?.join(APP_EXECUTABLE);
    sibling.is_file().then_some(AppLocation::Sibling(sibling))
}

/// Starts the app without waiting for it. A bundle is opened by absolute path,
/// never by display name: another installed app may share the name "Labonair".
pub fn launch_app(extra_args: &[String]) -> Result<(), String> {
    let cli_exe = std::env::current_exe()
        .and_then(|path| path.canonicalize())
        .map_err(|error| format!("could not resolve the CLI executable: {error}"))?;
    let location = locate_app(&cli_exe)
        .ok_or_else(|| format!("no Labonair app found next to {}", cli_exe.display()))?;
    let mut command = match &location {
        AppLocation::Bundle(bundle) => {
            let mut command = Command::new("/usr/bin/open");
            command.arg(bundle);
            if !extra_args.is_empty() {
                command.arg("--args").args(extra_args);
            }
            command
        }
        AppLocation::Sibling(executable) => {
            let mut command = Command::new(executable);
            command.args(extra_args);
            command
        }
    };
    command
        .spawn()
        .map(drop)
        .map_err(|error| format!("could not start Labonair: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_enclosing_bundle() {
        let exe = Path::new("/Applications/Labonair.app/Contents/MacOS/labonair-cli");
        assert_eq!(
            locate_app(exe),
            Some(AppLocation::Bundle("/Applications/Labonair.app".into()))
        );
    }

    #[test]
    fn unbundled_and_siblingless_executables_find_nothing() {
        assert_eq!(locate_app(Path::new("/nonexistent/dir/labonair-cli")), None);
    }
}
