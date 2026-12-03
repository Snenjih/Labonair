// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Safe planning and creation of a user PATH link for the packaged app.

use std::path::{Path, PathBuf};

use labonair_command_palette_core::{CommandDescriptor, CommandId, CommandProvider};

pub const INSTALL_COMMAND: CommandId = CommandId::new("cli::InstallLabonairInPath");

#[derive(Clone, Copy, Debug, Default)]
pub struct PathInstallCommandProvider;

impl CommandProvider for PathInstallCommandProvider {
    fn commands(&self) -> Vec<CommandDescriptor> {
        vec![CommandDescriptor::new(
            INSTALL_COMMAND,
            "Install Labonair in PATH",
            "Application",
        )]
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PathInstallPlan {
    pub executable: PathBuf,
    pub link: PathBuf,
}

#[derive(Debug, thiserror::Error)]
pub enum PathInstallError {
    #[error("the running executable is not inside the packaged Labonair.app bundle")]
    NotPackaged,
    #[error("no existing user-owned writable directory on PATH was found")]
    NoPathDirectory,
    #[error("the install source is not a regular executable file: {0}")]
    InvalidSource(PathBuf),
    #[error("the PATH directory is no longer a user-owned writable directory: {0}")]
    InvalidDirectory(PathBuf),
    #[error("the destination already exists and was left unchanged: {0}")]
    AlreadyExists(PathBuf),
    #[error("Labonair is already linked at {0}")]
    AlreadyInstalled(PathBuf),
    #[error("could not create PATH link: {0}")]
    Io(#[from] std::io::Error),
}

pub fn plan_current() -> Result<PathInstallPlan, PathInstallError> {
    let executable = std::env::current_exe()?;
    if !is_packaged_executable(&executable) {
        return Err(PathInstallError::NotPackaged);
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    let uid = current_uid();
    let directory = std::env::split_paths(&path)
        .find(|candidate| is_user_writable_directory(candidate, uid))
        .ok_or(PathInstallError::NoPathDirectory)?;
    Ok(PathInstallPlan {
        executable,
        link: directory.join("labonair"),
    })
}

pub fn install(plan: &PathInstallPlan) -> Result<(), PathInstallError> {
    if !is_packaged_executable(&plan.executable) {
        return Err(PathInstallError::NotPackaged);
    }
    let metadata = std::fs::metadata(&plan.executable)
        .map_err(|_| PathInstallError::InvalidSource(plan.executable.clone()))?;
    if !metadata.is_file() || !is_executable(&plan.executable) {
        return Err(PathInstallError::InvalidSource(plan.executable.clone()));
    }
    let parent = plan
        .link
        .parent()
        .ok_or_else(|| PathInstallError::InvalidDirectory(plan.link.clone()))?;
    if !is_user_writable_directory(parent, current_uid()) {
        return Err(PathInstallError::InvalidDirectory(parent.to_owned()));
    }
    match std::fs::symlink_metadata(&plan.link) {
        Ok(_) => {
            if std::fs::read_link(&plan.link).ok().as_deref() == Some(plan.executable.as_path()) {
                return Err(PathInstallError::AlreadyInstalled(plan.link.clone()));
            }
            return Err(PathInstallError::AlreadyExists(plan.link.clone()));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    create_symlink(&plan.executable, &plan.link).map_err(|error| {
        if error.kind() == std::io::ErrorKind::AlreadyExists {
            PathInstallError::AlreadyExists(plan.link.clone())
        } else {
            PathInstallError::Io(error)
        }
    })
}

fn is_packaged_executable(path: &Path) -> bool {
    let components = path.components().collect::<Vec<_>>();
    components.len() >= 4
        && components[components.len() - 4].as_os_str() == "Labonair.app"
        && components[components.len() - 3].as_os_str() == "Contents"
        && components[components.len() - 2].as_os_str() == "MacOS"
        && components[components.len() - 1].as_os_str() == "labonair"
}

#[cfg(unix)]
fn current_uid() -> u32 {
    // SAFETY: geteuid has no preconditions and returns the effective uid.
    unsafe { libc::geteuid() }
}

#[cfg(not(unix))]
fn current_uid() -> u32 {
    0
}

#[cfg(unix)]
fn is_user_writable_directory(path: &Path, uid: u32) -> bool {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(path).is_ok_and(|metadata| {
        metadata.is_dir() && metadata.uid() == uid && metadata.mode() & 0o200 != 0
    })
}

#[cfg(not(unix))]
fn is_user_writable_directory(_path: &Path, _uid: u32) -> bool {
    false
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).is_ok_and(|metadata| metadata.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable(_path: &Path) -> bool {
    false
}

#[cfg(unix)]
fn create_symlink(source: &Path, link: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(source, link)
}

#[cfg(not(unix))]
fn create_symlink(_source: &Path, _link: &Path) -> std::io::Result<()> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "symlinks are supported only on Unix",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);
    impl TempDir {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "labonair-path-install-{}-{}",
                std::process::id(),
                rand_suffix()
            ));
            std::fs::create_dir_all(&path).expect("create temp dir");
            Self(path)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn rand_suffix() -> u128 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    }
    fn plan(root: &Path) -> PathInstallPlan {
        let bundle = root.join("Labonair.app/Contents/MacOS");
        std::fs::create_dir_all(&bundle).expect("bundle dirs");
        let executable = bundle.join("labonair");
        std::fs::write(&executable, "binary").expect("executable");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755))
                .expect("chmod");
        }
        let bin = root.join("bin");
        std::fs::create_dir_all(&bin).expect("bin");
        PathInstallPlan {
            executable,
            link: bin.join("labonair"),
        }
    }

    #[test]
    fn creates_link_and_recognizes_already_installed() {
        let temp = TempDir::new();
        let plan = plan(&temp.0);
        assert!(install(&plan).is_ok());
        assert_eq!(
            std::fs::read_link(&plan.link).expect("link"),
            plan.executable
        );
        assert!(matches!(
            install(&plan),
            Err(PathInstallError::AlreadyInstalled(_))
        ));
    }

    #[test]
    fn preserves_an_existing_destination() {
        let temp = TempDir::new();
        let plan = plan(&temp.0);
        std::fs::write(&plan.link, "keep me").expect("existing file");
        assert!(matches!(
            install(&plan),
            Err(PathInstallError::AlreadyExists(_))
        ));
        assert_eq!(
            std::fs::read(&plan.link).expect("preserved file"),
            b"keep me"
        );
    }

    #[test]
    fn rejects_executables_outside_the_app_bundle() {
        let temp = TempDir::new();
        let plan = PathInstallPlan {
            executable: temp.0.join("labonair"),
            link: temp.0.join("bin/labonair"),
        };
        assert!(matches!(install(&plan), Err(PathInstallError::NotPackaged)));
    }
}
