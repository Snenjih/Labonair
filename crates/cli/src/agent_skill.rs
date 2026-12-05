// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Safe setup and inspection for the user-facing Labonair agent skill.

use labonair_command_palette_core::{CommandDescriptor, CommandId, CommandProvider};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const INSTALL_COMMAND: CommandId = CommandId::new("cli::InstallLabonairForAgents");
pub const SKILL_TEXT: &str = "---\nname: labonair\ndescription: Use Labonair terminal, workspace, pane, and automation commands safely.\n---\n\n<!-- labonair-managed-skill-v1 -->\n\nBefore using Labonair, read the installed CLI help with `labonair help`. Discover available automation methods with `labonair api list`, and read a method's current schema with `labonair api describe METHOD`. Do not assume command arguments from memory when the installed CLI can describe them.\n\nUse the CLI only for the operation the user requested. Prefer `--json` for machine-readable output. Avoid sending secrets or private command arguments to public event subscriptions.\n";

#[derive(Clone, Copy, Debug, Default)]
pub struct InstallCommandProvider;

impl CommandProvider for InstallCommandProvider {
    fn commands(&self) -> Vec<CommandDescriptor> {
        vec![CommandDescriptor::new(
            INSTALL_COMMAND,
            "Install Labonair for Agents",
            "Application",
        )]
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Agent {
    Claude,
    Codex,
}

impl Agent {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkillStatus {
    Current,
    Outdated,
    Missing,
    Foreign,
    Unreadable,
    Unsupported,
}

impl SkillStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Current => "current",
            Self::Outdated => "outdated",
            Self::Missing => "missing",
            Self::Foreign => "foreign",
            Self::Unreadable => "unreadable",
            Self::Unsupported => "unsupported",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct TargetStatus {
    pub agent: Agent,
    pub path: PathBuf,
    pub status: SkillStatus,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SkillEnvironment {
    pub home: PathBuf,
    pub claude_config_dir: Option<PathBuf>,
    pub codex_home: Option<PathBuf>,
    pub project_root: PathBuf,
}

#[derive(Debug, thiserror::Error)]
pub enum SkillError {
    #[error("could not resolve the user's home directory")]
    MissingHome,
    #[error("skill destinations must be absolute paths: {0}")]
    RelativePath(PathBuf),
    #[error("unsafe symlink in skill destination: {0}")]
    Symlink(PathBuf),
    #[error("skill destination is not a directory: {0}")]
    NotDirectory(PathBuf),
    #[error("could not read skill file {path}: {source}")]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("could not write skill file {path}: {source}")]
    Write {
        path: PathBuf,
        source: std::io::Error,
    },
}

impl SkillEnvironment {
    pub fn from_process(project_root: PathBuf) -> Result<Self, SkillError> {
        let home = dirs::home_dir().ok_or(SkillError::MissingHome)?;
        Ok(Self {
            home,
            claude_config_dir: std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from),
            codex_home: std::env::var_os("CODEX_HOME").map(PathBuf::from),
            project_root,
        })
    }

    pub fn targets(
        &self,
        project: bool,
        agents: &[Agent],
    ) -> Result<Vec<TargetStatus>, SkillError> {
        let mut targets = Vec::new();
        for agent in agents {
            let root = if project {
                self.project_root.clone()
            } else {
                match agent {
                    Agent::Claude => self
                        .claude_config_dir
                        .clone()
                        .unwrap_or_else(|| self.home.join(".claude")),
                    Agent::Codex => self.codex_home.clone().unwrap_or_else(|| {
                        // The cross-agent user skill directory is the default
                        // requested by the Labonair integration contract.
                        self.home.join(".agents")
                    }),
                }
            };
            if !root.is_absolute() {
                return Err(SkillError::RelativePath(root));
            }
            let root = resolve_root(&root)?;
            let path = match (project, agent) {
                (true, Agent::Claude) => root.join(".claude/skills/labonair"),
                (true, Agent::Codex) => root.join(".agents/skills/labonair"),
                (false, Agent::Claude) => root.join("skills/labonair"),
                (false, Agent::Codex) if self.codex_home.is_some() => root.join("skills/labonair"),
                (false, Agent::Codex) => root.join("skills/labonair"),
            };
            targets.push(TargetStatus {
                agent: *agent,
                status: inspect(&path),
                path,
            });
        }
        Ok(targets)
    }
}

pub fn plan_user_targets() -> Result<Vec<TargetStatus>, SkillError> {
    let project_root = std::env::current_dir().map_err(|source| SkillError::Read {
        path: PathBuf::from("."),
        source,
    })?;
    let environment = SkillEnvironment::from_process(project_root)?;
    environment.targets(false, &[Agent::Claude, Agent::Codex])
}

pub fn setup(targets: &[TargetStatus], force: bool, dry_run: bool) -> Vec<TargetStatus> {
    targets
        .iter()
        .map(|target| {
            let status = if dry_run {
                target.status
            } else {
                match inspect(&target.path) {
                    SkillStatus::Current => SkillStatus::Current,
                    SkillStatus::Missing => write_generated(&target.path, false)
                        .map_or_else(|_| SkillStatus::Unreadable, |_| inspect(&target.path)),
                    SkillStatus::Outdated | SkillStatus::Foreign if force => {
                        write_generated(&target.path, true)
                            .map_or_else(|_| SkillStatus::Unreadable, |_| inspect(&target.path))
                    }
                    status => status,
                }
            };
            TargetStatus {
                agent: target.agent,
                path: target.path.clone(),
                status,
            }
        })
        .collect()
}

pub fn remove(targets: &[TargetStatus], dry_run: bool) -> Vec<TargetStatus> {
    targets
        .iter()
        .map(|target| {
            let status = if dry_run {
                target.status
            } else if matches!(target.status, SkillStatus::Current) {
                remove_generated(&target.path).unwrap_or(SkillStatus::Unreadable)
            } else {
                target.status
            };
            TargetStatus {
                agent: target.agent,
                path: target.path.clone(),
                status,
            }
        })
        .collect()
}

fn inspect(path: &Path) -> SkillStatus {
    let metadata = match std::fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return SkillStatus::Missing,
        Err(_) => return SkillStatus::Unreadable,
    };
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return SkillStatus::Foreign;
    }
    let file = path.join("SKILL.md");
    let metadata = match std::fs::symlink_metadata(&file) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return SkillStatus::Foreign,
        Err(_) => return SkillStatus::Unreadable,
    };
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return SkillStatus::Foreign;
    }
    match std::fs::read_to_string(&file) {
        Ok(contents) if contents == SKILL_TEXT => SkillStatus::Current,
        Ok(contents) if contents.contains("<!-- labonair-managed-skill-v") => SkillStatus::Outdated,
        Ok(_) => SkillStatus::Foreign,
        Err(_) => SkillStatus::Unreadable,
    }
}

fn ensure_child_directory(parent: &Path, child: &str) -> Result<PathBuf, SkillError> {
    let path = parent.join(child);
    match std::fs::symlink_metadata(&path) {
        Ok(metadata) if metadata.file_type().is_symlink() => return Err(SkillError::Symlink(path)),
        Ok(metadata) if !metadata.is_dir() => return Err(SkillError::NotDirectory(path)),
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            std::fs::create_dir(&path).map_err(|source| SkillError::Write {
                path: path.clone(),
                source,
            })?;
        }
        Err(source) => {
            return Err(SkillError::Write {
                path: path.clone(),
                source,
            })
        }
    }
    Ok(path)
}

fn resolve_root(root: &Path) -> Result<PathBuf, SkillError> {
    let mut missing = Vec::new();
    let mut ancestor = root;
    loop {
        match std::fs::symlink_metadata(ancestor) {
            Ok(metadata) => {
                if metadata.file_type().is_symlink() {
                    return Err(SkillError::Symlink(ancestor.to_owned()));
                }
                if !metadata.is_dir() {
                    return Err(SkillError::NotDirectory(ancestor.to_owned()));
                }
                let mut resolved =
                    std::fs::canonicalize(ancestor).map_err(|source| SkillError::Write {
                        path: ancestor.to_owned(),
                        source,
                    })?;
                for component in missing.iter().rev() {
                    resolved.push(component);
                }
                return Ok(resolved);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let Some(name) = ancestor.file_name() else {
                    return Err(SkillError::NotDirectory(root.to_owned()));
                };
                missing.push(name.to_owned());
                ancestor = ancestor
                    .parent()
                    .ok_or_else(|| SkillError::NotDirectory(root.to_owned()))?;
            }
            Err(source) => {
                return Err(SkillError::Write {
                    path: ancestor.to_owned(),
                    source,
                })
            }
        }
    }
}

fn ensure_directory_path(path: &Path) -> Result<(), SkillError> {
    let mut missing = Vec::new();
    let mut ancestor = path;
    loop {
        match std::fs::symlink_metadata(ancestor) {
            Ok(metadata) => {
                if metadata.file_type().is_symlink() {
                    return Err(SkillError::Symlink(ancestor.to_owned()));
                }
                if !metadata.is_dir() {
                    return Err(SkillError::NotDirectory(ancestor.to_owned()));
                }
                let mut current = ancestor.to_owned();
                for component in missing.iter().rev() {
                    current.push(component);
                    match std::fs::symlink_metadata(&current) {
                        Ok(metadata) if metadata.file_type().is_symlink() => {
                            return Err(SkillError::Symlink(current))
                        }
                        Ok(metadata) if !metadata.is_dir() => {
                            return Err(SkillError::NotDirectory(current))
                        }
                        Ok(_) => {}
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                            std::fs::create_dir(&current).map_err(|source| SkillError::Write {
                                path: current.clone(),
                                source,
                            })?;
                        }
                        Err(source) => {
                            return Err(SkillError::Write {
                                path: current,
                                source,
                            })
                        }
                    }
                }
                return Ok(());
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let Some(name) = ancestor.file_name() else {
                    return Err(SkillError::NotDirectory(path.to_owned()));
                };
                missing.push(name.to_owned());
                ancestor = ancestor
                    .parent()
                    .ok_or_else(|| SkillError::NotDirectory(path.to_owned()))?;
            }
            Err(source) => {
                return Err(SkillError::Write {
                    path: ancestor.to_owned(),
                    source,
                })
            }
        }
    }
}

fn write_generated(target: &Path, replace_file: bool) -> Result<(), SkillError> {
    let parent = target
        .parent()
        .ok_or_else(|| SkillError::NotDirectory(target.into()))?;
    ensure_directory_path(parent)?;
    let skill_dir = ensure_child_directory(parent, "labonair")?;
    let skill_file = skill_dir.join("SKILL.md");
    match std::fs::symlink_metadata(&skill_file) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            return Err(SkillError::Symlink(skill_file))
        }
        Ok(_) if !replace_file => return Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(source) => {
            return Err(SkillError::Write {
                path: skill_file,
                source,
            })
        }
        _ => {}
    }
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let temporary = skill_dir.join(format!(".SKILL.md.{}.{}.tmp", std::process::id(), nonce));
    let write = (|| {
        use std::io::Write;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        file.write_all(SKILL_TEXT.as_bytes())?;
        file.sync_all()?;
        std::fs::rename(&temporary, &skill_file)?;
        std::fs::File::open(&skill_dir)?.sync_all()
    })();
    if let Err(source) = write {
        let _ = std::fs::remove_file(&temporary);
        return Err(SkillError::Write {
            path: skill_file,
            source,
        });
    }
    Ok(())
}

fn remove_generated(target: &Path) -> Result<SkillStatus, SkillError> {
    if inspect(target) != SkillStatus::Current {
        return Ok(inspect(target));
    }
    let file = target.join("SKILL.md");
    std::fs::remove_file(&file).map_err(|source| SkillError::Write { path: file, source })?;
    let _ = std::fs::remove_dir(target);
    if let Some(skills) = target.parent() {
        let _ = std::fs::remove_dir(skills);
    }
    Ok(SkillStatus::Missing)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);
    impl TempDir {
        fn new() -> Self {
            // The clock only ticks in microseconds on macOS, so parallel
            // tests need a counter to get distinct directories.
            static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!(
                "labonair-agent-skill-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&path).expect("create temp directory");
            // Targets are resolved through symlinks; macOS temp dirs sit
            // behind one (`/var` -> `/private/var`).
            Self(std::fs::canonicalize(path).expect("resolve temp directory"))
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn environment(root: &Path) -> SkillEnvironment {
        SkillEnvironment {
            home: root.join("home"),
            claude_config_dir: Some(root.join("claude-config")),
            codex_home: Some(root.join("codex-home")),
            project_root: root.join("project"),
        }
    }

    #[test]
    fn target_paths_honor_agent_environment_and_project_scope() {
        let temp = TempDir::new();
        let env = environment(&temp.0);
        let user = env
            .targets(false, &[Agent::Claude, Agent::Codex])
            .expect("user targets");
        assert_eq!(user[0].path, temp.0.join("claude-config/skills/labonair"));
        assert_eq!(user[1].path, temp.0.join("codex-home/skills/labonair"));
        let project = env
            .targets(true, &[Agent::Claude, Agent::Codex])
            .expect("project targets");
        assert_eq!(
            project[0].path,
            temp.0.join("project/.claude/skills/labonair")
        );
        assert_eq!(
            project[1].path,
            temp.0.join("project/.agents/skills/labonair")
        );
        let defaults = SkillEnvironment {
            home: temp.0.join("default-home"),
            claude_config_dir: None,
            codex_home: None,
            project_root: temp.0.join("project"),
        };
        let defaults = defaults
            .targets(false, &[Agent::Claude, Agent::Codex])
            .expect("default targets");
        assert_eq!(
            defaults[0].path,
            temp.0.join("default-home/.claude/skills/labonair")
        );
        assert_eq!(
            defaults[1].path,
            temp.0.join("default-home/.agents/skills/labonair")
        );
    }

    #[test]
    fn setup_is_idempotent_and_remove_only_deletes_generated_content() {
        let temp = TempDir::new();
        let target = temp.0.join(".agents/skills/labonair");
        let entry = TargetStatus {
            agent: Agent::Codex,
            path: target.clone(),
            status: SkillStatus::Missing,
        };
        let installed = setup(&[entry], false, false);
        assert_eq!(installed[0].status, SkillStatus::Current);
        let current = vec![TargetStatus {
            status: inspect(&target),
            ..installed[0].clone()
        }];
        assert_eq!(
            setup(&current, false, false)[0].status,
            SkillStatus::Current
        );
        std::fs::write(target.join("reference.md"), "user-owned").expect("unrelated file");
        assert_eq!(remove(&current, false)[0].status, SkillStatus::Missing);
        assert_eq!(
            std::fs::read_to_string(target.join("reference.md")).expect("preserved reference"),
            "user-owned"
        );
        std::fs::remove_dir_all(&target).expect("remove preserved fixture");
    }

    #[test]
    fn status_json_uses_stable_agent_and_state_names() {
        let value = serde_json::to_value(TargetStatus {
            agent: Agent::Claude,
            path: PathBuf::from("/tmp/skills/labonair"),
            status: SkillStatus::Outdated,
        })
        .expect("serialize status");
        assert_eq!(value["agent"], "claude");
        assert_eq!(value["status"], "outdated");
        assert_eq!(value["path"], "/tmp/skills/labonair");
    }

    #[test]
    fn foreign_and_modified_skills_are_preserved_without_force() {
        let temp = TempDir::new();
        let target = temp.0.join("skills/labonair");
        std::fs::create_dir_all(&target).expect("skill directory");
        std::fs::write(target.join("SKILL.md"), "user content").expect("foreign skill");
        let foreign = TargetStatus {
            agent: Agent::Claude,
            path: target.clone(),
            status: inspect(&target),
        };
        assert_eq!(foreign.status, SkillStatus::Foreign);
        assert_eq!(
            setup(std::slice::from_ref(&foreign), false, false)[0].status,
            SkillStatus::Foreign
        );
        assert_eq!(
            std::fs::read_to_string(target.join("SKILL.md")).expect("read"),
            "user content"
        );
        assert_eq!(
            setup(&[foreign], true, false)[0].status,
            SkillStatus::Current
        );
        std::fs::write(
            target.join("SKILL.md"),
            "<!-- labonair-managed-skill-v1 -->\nuser edit",
        )
        .expect("modify managed file");
        let edited = TargetStatus {
            agent: Agent::Claude,
            path: target.clone(),
            status: inspect(&target),
        };
        assert_eq!(edited.status, SkillStatus::Outdated);
        assert_eq!(remove(&[edited], false)[0].status, SkillStatus::Outdated);
        assert!(target.join("SKILL.md").exists());
    }

    #[test]
    fn dry_run_does_not_create_destination() {
        let temp = TempDir::new();
        let target = temp.0.join(".agents/skills/labonair");
        let entry = TargetStatus {
            agent: Agent::Codex,
            path: target.clone(),
            status: SkillStatus::Missing,
        };
        assert_eq!(setup(&[entry], false, true)[0].status, SkillStatus::Missing);
        assert!(!target.exists());
    }

    #[cfg(unix)]
    #[test]
    fn setup_refuses_symlinked_skill_directory() {
        use std::os::unix::fs::symlink;
        let temp = TempDir::new();
        let outside = temp.0.join("outside");
        std::fs::create_dir_all(&outside).expect("outside dir");
        let parent = temp.0.join(".agents/skills");
        std::fs::create_dir_all(&parent).expect("skills dir");
        symlink(&outside, parent.join("labonair")).expect("symlink");
        let entry = TargetStatus {
            agent: Agent::Codex,
            path: parent.join("labonair"),
            status: SkillStatus::Foreign,
        };
        let result = setup(&[entry], true, false);
        assert_eq!(result[0].status, SkillStatus::Unreadable);
        assert!(!outside.join("SKILL.md").exists());
    }
}
