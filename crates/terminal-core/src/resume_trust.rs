//! Conservative trust evaluation for authenticated program-resume reports.

use crate::resume_protocol::ResumeReport;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlagArity {
    None,
    One,
    Optional,
    Many,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlagAction {
    Keep,
    Drop,
    Refuse,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResumeFlagRule {
    pub action: FlagAction,
    pub arity: FlagArity,
}

/// A user-authored trust rule. No rule means no automatic launch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResumeTrustRule {
    /// Program basename; a path in a report must end in this exact basename.
    pub program: String,
    /// Optional allowed directory root. It is canonicalized for every decision.
    pub directory: Option<PathBuf>,
    /// Required exact arguments immediately after argv[0], for subcommands or
    /// stable command shapes such as `codex resume`.
    pub argument_prefix: Vec<String>,
    /// Every other flag must appear here. Unlisted operands are refused.
    pub flags: BTreeMap<String, ResumeFlagRule>,
    /// Permission-bypass flags are dropped unless the user opts in explicitly.
    pub allow_privilege_bypass: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResumeTrustDecision {
    Trusted { argv: Vec<String>, cwd: PathBuf },
    RequiresConfirmation { reason: &'static str },
}

const PRIVILEGE_BYPASS_FLAGS: &[&str] = &[
    "--dangerously-skip-permissions",
    "--allow-dangerously-skip-permissions",
    "--yolo",
    "--no-sandbox",
    "--trust-all-tools",
];

/// Apply one explicit user rule to a parsed report. This function never starts
/// a process; callers must launch only `Trusted` results with the exact argv
/// and canonical cwd returned here.
pub fn evaluate_resume_trust(
    report: &ResumeReport,
    rules: &[ResumeTrustRule],
) -> ResumeTrustDecision {
    let Some(argv) = report.argv.as_ref() else {
        return ResumeTrustDecision::RequiresConfirmation {
            reason: "clear_report",
        };
    };
    let Some(cwd) = report.cwd.as_deref() else {
        return ResumeTrustDecision::RequiresConfirmation {
            reason: "cwd_missing",
        };
    };
    let Ok(cwd) = std::fs::canonicalize(cwd) else {
        return ResumeTrustDecision::RequiresConfirmation {
            reason: "cwd_unavailable",
        };
    };
    if !cwd.is_dir() {
        return ResumeTrustDecision::RequiresConfirmation {
            reason: "cwd_unavailable",
        };
    }
    let executable = Path::new(&argv[0]);
    let program = executable
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    let Some(rule) = rules.iter().find(|rule| rule.program == program) else {
        return ResumeTrustDecision::RequiresConfirmation { reason: "no_rule" };
    };
    if let Some(directory) = &rule.directory {
        let Ok(root) = std::fs::canonicalize(directory) else {
            return ResumeTrustDecision::RequiresConfirmation {
                reason: "dir_not_allowed",
            };
        };
        if !root.is_dir() || !cwd.starts_with(&root) {
            return ResumeTrustDecision::RequiresConfirmation {
                reason: "dir_not_allowed",
            };
        }
    }
    if executable.is_absolute() {
        let Ok(real_executable) = std::fs::canonicalize(executable) else {
            return ResumeTrustDecision::RequiresConfirmation {
                reason: "launch_unreadable",
            };
        };
        let Ok(metadata) = std::fs::metadata(&real_executable) else {
            return ResumeTrustDecision::RequiresConfirmation {
                reason: "launch_unreadable",
            };
        };
        if !metadata.is_file() || !is_executable(&metadata) {
            return ResumeTrustDecision::RequiresConfirmation {
                reason: "launch_unreadable",
            };
        }
    } else {
        // Auto-launching a PATH lookup would trust a value that can change
        // after the report was accepted. A user can still inspect/confirm it.
        return ResumeTrustDecision::RequiresConfirmation {
            reason: "launch_unreadable",
        };
    }
    if argv.len() < rule.argument_prefix.len() + 1
        || argv[1..].get(..rule.argument_prefix.len()) != Some(rule.argument_prefix.as_slice())
    {
        return ResumeTrustDecision::RequiresConfirmation {
            reason: "program_differs",
        };
    }
    let mut trusted_argv = vec![real_program_path(executable)];
    trusted_argv.extend(rule.argument_prefix.iter().cloned());
    let mut index = 1 + rule.argument_prefix.len();
    while index < argv.len() {
        let raw_flag = &argv[index];
        if !raw_flag.starts_with('-') || raw_flag == "-" {
            return ResumeTrustDecision::RequiresConfirmation {
                reason: "extra_argument",
            };
        }
        let (flag, inline_value) = raw_flag
            .split_once('=')
            .map_or((raw_flag.as_str(), None), |(flag, value)| {
                (flag, Some(value))
            });
        let bypass = PRIVILEGE_BYPASS_FLAGS.contains(&flag);
        if bypass && !rule.allow_privilege_bypass {
            index += 1;
            if inline_value.is_none() {
                index += consumed_arity(argv, index - 1, FlagArity::None).unwrap_or(0);
            }
            continue;
        }
        let Some(flag_rule) = rule.flags.get(flag) else {
            return ResumeTrustDecision::RequiresConfirmation {
                reason: "flag_not_listed",
            };
        };
        if flag_rule.action == FlagAction::Refuse {
            return ResumeTrustDecision::RequiresConfirmation {
                reason: "flag_not_listed",
            };
        }
        let consumed = if inline_value.is_some() && flag_rule.arity != FlagArity::None {
            Some(0)
        } else {
            consumed_arity(argv, index, flag_rule.arity)
        };
        let Some(consumed) = consumed else {
            return ResumeTrustDecision::RequiresConfirmation {
                reason: "flag_value",
            };
        };
        if inline_value.is_some() && flag_rule.arity == FlagArity::None {
            return ResumeTrustDecision::RequiresConfirmation {
                reason: "flag_value",
            };
        }
        if flag_rule.action == FlagAction::Keep {
            trusted_argv.push(raw_flag.clone());
            if inline_value.is_none() && consumed > 0 {
                trusted_argv.extend(argv[index + 1..index + 1 + consumed].iter().cloned());
            }
        }
        index += 1 + consumed;
    }
    ResumeTrustDecision::Trusted {
        argv: trusted_argv,
        cwd,
    }
}

fn consumed_arity(argv: &[String], index: usize, arity: FlagArity) -> Option<usize> {
    let has_next = argv
        .get(index + 1)
        .is_some_and(|value| !value.starts_with('-'));
    match arity {
        FlagArity::None => Some(0),
        FlagArity::One if has_next => Some(1),
        FlagArity::Optional => Some(usize::from(has_next)),
        FlagArity::Many if has_next => {
            let count = argv[index + 1..]
                .iter()
                .take_while(|value| !value.starts_with('-'))
                .count();
            (count > 0).then_some(count)
        }
        FlagArity::One | FlagArity::Many => None,
    }
}

fn real_program_path(path: &Path) -> String {
    std::fs::canonicalize(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

#[cfg(unix)]
fn is_executable(metadata: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    metadata.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn is_executable(metadata: &std::fs::Metadata) -> bool {
    metadata.is_file()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (PathBuf, PathBuf, ResumeTrustRule) {
        let root = std::env::temp_dir().join(format!("resume-trust-{}", uuid::Uuid::new_v4()));
        let cwd = root.join("project");
        std::fs::create_dir_all(&cwd).expect("create cwd");
        let program = std::fs::canonicalize("/bin/sh")
            .expect("shell executable")
            .file_name()
            .and_then(|name| name.to_str())
            .expect("shell basename")
            .to_owned();
        let rule = ResumeTrustRule {
            program,
            directory: Some(root.clone()),
            argument_prefix: vec!["-c".into(), "true".into()],
            flags: BTreeMap::new(),
            allow_privilege_bypass: false,
        };
        (root, cwd, rule)
    }

    fn report(program: String, args: &[&str], cwd: &Path) -> ResumeReport {
        let mut argv = vec![program];
        argv.extend(args.iter().map(|arg| (*arg).to_string()));
        ResumeReport {
            pid: 7,
            time: 100,
            argv: Some(argv),
            cwd: Some(cwd.to_string_lossy().into_owned()),
            clear: false,
        }
    }

    #[test]
    fn explicit_rule_requires_directory_and_absolute_executable() {
        let (root, cwd, rule) = setup();
        let executable = std::fs::canonicalize("/bin/sh").expect("shell executable");
        let decision = evaluate_resume_trust(
            &report(
                executable.to_string_lossy().into_owned(),
                &["-c", "true"],
                &cwd,
            ),
            &[rule],
        );
        assert!(matches!(decision, ResumeTrustDecision::Trusted { .. }));
        std::fs::remove_dir_all(root).expect("cleanup");
    }

    #[test]
    fn unlisted_flag_and_changed_directory_symlink_are_not_trusted() {
        let (root, cwd, rule) = setup();
        let executable = std::fs::canonicalize("/bin/sh").expect("shell executable");
        assert_eq!(
            evaluate_resume_trust(
                &report(
                    executable.to_string_lossy().into_owned(),
                    &["-c", "true", "--unknown"],
                    &cwd
                ),
                std::slice::from_ref(&rule)
            ),
            ResumeTrustDecision::RequiresConfirmation {
                reason: "flag_not_listed"
            }
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let link = root.join("link");
            symlink(&cwd, &link).expect("create inside link");
            let linked = report(
                executable.to_string_lossy().into_owned(),
                &["-c", "true"],
                &link,
            );
            assert!(matches!(
                evaluate_resume_trust(&linked, std::slice::from_ref(&rule)),
                ResumeTrustDecision::Trusted { .. }
            ));
            std::fs::remove_file(&link).expect("remove link");
            symlink("/tmp", &link).expect("point link outside rule");
            assert_eq!(
                evaluate_resume_trust(
                    &linked,
                    &[ResumeTrustRule {
                        directory: Some(root.clone()),
                        ..setup().2
                    }]
                ),
                ResumeTrustDecision::RequiresConfirmation {
                    reason: "dir_not_allowed"
                }
            );
        }
        std::fs::remove_dir_all(root).expect("cleanup");
    }

    #[test]
    fn bypass_flags_are_dropped_by_default() {
        let (root, cwd, rule) = setup();
        let executable = std::fs::canonicalize("/bin/sh").expect("shell executable");
        let decision = evaluate_resume_trust(
            &report(
                executable.to_string_lossy().into_owned(),
                &["-c", "true", "--yolo"],
                &cwd,
            ),
            &[rule],
        );
        assert!(
            matches!(decision, ResumeTrustDecision::Trusted { argv, .. } if !argv.iter().any(|arg| arg == "--yolo"))
        );
        std::fs::remove_dir_all(root).expect("cleanup");
    }

    #[test]
    fn flag_arity_and_argument_lists_are_strict() {
        let (root, cwd, mut rule) = setup();
        let executable = std::fs::canonicalize("/bin/sh").expect("shell executable");
        rule.argument_prefix.clear();
        rule.flags.insert(
            "--session".into(),
            ResumeFlagRule {
                action: FlagAction::Keep,
                arity: FlagArity::One,
            },
        );
        assert_eq!(
            evaluate_resume_trust(
                &report(
                    executable.to_string_lossy().into_owned(),
                    &["--session"],
                    &cwd
                ),
                std::slice::from_ref(&rule),
            ),
            ResumeTrustDecision::RequiresConfirmation {
                reason: "flag_value"
            }
        );
        assert!(matches!(
            evaluate_resume_trust(
                &report(executable.to_string_lossy().into_owned(), &["--session", "id-1"], &cwd),
                std::slice::from_ref(&rule),
            ),
            ResumeTrustDecision::Trusted { argv, .. } if argv.last().is_some_and(|arg| arg == "id-1")
        ));
        rule.flags.insert(
            "--session".into(),
            ResumeFlagRule {
                action: FlagAction::Drop,
                arity: FlagArity::One,
            },
        );
        assert!(matches!(
            evaluate_resume_trust(
                &report(executable.to_string_lossy().into_owned(), &["--session", "id-1"], &cwd),
                &[rule],
            ),
            ResumeTrustDecision::Trusted { argv, .. } if !argv.iter().any(|arg| arg == "--session" || arg == "id-1")
        ));
        std::fs::remove_dir_all(root).expect("cleanup");
    }

    #[test]
    fn no_rule_relative_binary_and_unlisted_operand_require_confirmation() {
        let (root, cwd, rule) = setup();
        let executable = std::fs::canonicalize("/bin/sh").expect("shell executable");
        let relative_program = executable
            .file_name()
            .and_then(|name| name.to_str())
            .expect("shell basename")
            .to_owned();
        assert_eq!(
            evaluate_resume_trust(
                &report(
                    executable.to_string_lossy().into_owned(),
                    &["-c", "true"],
                    &cwd
                ),
                &[]
            ),
            ResumeTrustDecision::RequiresConfirmation { reason: "no_rule" }
        );
        assert_eq!(
            evaluate_resume_trust(
                &report(relative_program, &["-c", "true"], &cwd),
                std::slice::from_ref(&rule)
            ),
            ResumeTrustDecision::RequiresConfirmation {
                reason: "launch_unreadable"
            }
        );
        assert_eq!(
            evaluate_resume_trust(
                &report(
                    executable.to_string_lossy().into_owned(),
                    &["-c", "true", "extra"],
                    &cwd
                ),
                &[rule]
            ),
            ResumeTrustDecision::RequiresConfirmation {
                reason: "extra_argument"
            }
        );
        std::fs::remove_dir_all(root).expect("cleanup");
    }
}
