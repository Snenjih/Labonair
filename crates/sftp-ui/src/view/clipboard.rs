// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Copy / cut / paste / duplicate: the pane-internal clipboard and the pure
//! planning of what a paste or duplicate does.

use super::paths::{join_path, parent_path};
use super::Side;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ClipMode {
    Copy,
    Cut,
}

/// Items marked by Copy or Cut; they stay on `side` until pasted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FileClip {
    pub side: Side,
    pub mode: ClipMode,
    pub paths: Vec<String>,
}

/// One filesystem action of a paste or duplicate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PasteStep {
    /// Same-side copy to the exact path `to`.
    Copy { from: String, to: String },
    /// Same-side move to the exact path `to`.
    Move { from: String, to: String },
    /// Cross-side copy, queued as an upload or download into the target dir.
    Transfer { from: String },
}

fn base_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

fn is_inside(dir: &str, folder: &str) -> bool {
    dir == folder || dir.strip_prefix(folder).is_some_and(|r| r.starts_with('/'))
}

/// `name` if free, else `stem copy.ext`, `stem copy 2.ext`, ...
pub(crate) fn unique_copy_name(name: &str, taken: &[String]) -> String {
    if !taken.iter().any(|t| t == name) {
        return name.to_string();
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => name.split_at(i),
        _ => (name, ""),
    };
    let mut n = 1u32;
    loop {
        let candidate = if n == 1 {
            format!("{stem} copy{ext}")
        } else {
            format!("{stem} copy {n}{ext}")
        };
        if !taken.iter().any(|t| *t == candidate) {
            return candidate;
        }
        n += 1;
    }
}

/// Steps that paste `clip` into `dir` of `target`. `existing` are the names
/// already listed in `dir`.
pub(crate) fn plan_paste(
    clip: &FileClip,
    target: Side,
    dir: &str,
    existing: &[String],
) -> Result<Vec<PasteStep>, String> {
    if clip.side != target {
        return match clip.mode {
            ClipMode::Copy => Ok(clip
                .paths
                .iter()
                .map(|from| PasteStep::Transfer { from: from.clone() })
                .collect()),
            ClipMode::Cut => Err(
                "Cut moves items within one pane. To move between local and remote, copy and then delete."
                    .to_string(),
            ),
        };
    }
    let mut taken = existing.to_vec();
    let mut steps = Vec::new();
    for from in &clip.paths {
        let name = base_name(from);
        if is_inside(dir, from) {
            return Err(format!("Cannot paste \u{201c}{name}\u{201d} into itself."));
        }
        match clip.mode {
            ClipMode::Copy => {
                let to = unique_copy_name(name, &taken);
                taken.push(to.clone());
                steps.push(PasteStep::Copy {
                    from: from.clone(),
                    to: join_path(dir, &to),
                });
            }
            ClipMode::Cut => {
                if parent_path(from) == dir {
                    continue;
                }
                if taken.iter().any(|t| t == name) {
                    return Err(format!("\u{201c}{name}\u{201d} already exists here."));
                }
                taken.push(name.to_string());
                steps.push(PasteStep::Move {
                    from: from.clone(),
                    to: join_path(dir, name),
                });
            }
        }
    }
    Ok(steps)
}

/// Copies of `paths` next to their originals (all living in `dir`).
pub(crate) fn plan_duplicate(paths: &[String], dir: &str, existing: &[String]) -> Vec<PasteStep> {
    let mut taken = existing.to_vec();
    paths
        .iter()
        .map(|from| {
            let to = unique_copy_name(base_name(from), &taken);
            taken.push(to.clone());
            PasteStep::Copy {
                from: from.clone(),
                to: join_path(dir, &to),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clip(side: Side, mode: ClipMode, paths: &[&str]) -> FileClip {
        FileClip {
            side,
            mode,
            paths: paths.iter().map(|p| p.to_string()).collect(),
        }
    }

    fn names(n: &[&str]) -> Vec<String> {
        n.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn copy_names_count_up_and_keep_the_extension() {
        assert_eq!(unique_copy_name("a.txt", &names(&["b"])), "a.txt");
        assert_eq!(unique_copy_name("a.txt", &names(&["a.txt"])), "a copy.txt");
        assert_eq!(
            unique_copy_name("a.txt", &names(&["a.txt", "a copy.txt"])),
            "a copy 2.txt"
        );
        assert_eq!(unique_copy_name(".env", &names(&[".env"])), ".env copy");
        assert_eq!(unique_copy_name("dir", &names(&["dir"])), "dir copy");
    }

    #[test]
    fn duplicate_never_reuses_a_name_inside_one_batch() {
        let steps = plan_duplicate(
            &names(&["/d/a", "/d/a copy"]),
            "/d",
            &names(&["a", "a copy"]),
        );
        let to: Vec<_> = steps
            .iter()
            .map(|s| match s {
                PasteStep::Copy { to, .. } => to.as_str(),
                _ => unreachable!(),
            })
            .collect();
        assert_eq!(to, ["/d/a copy 2", "/d/a copy copy"]);
    }

    #[test]
    fn same_side_copy_into_the_same_dir_renames() {
        let c = clip(Side::Local, ClipMode::Copy, &["/d/a.txt"]);
        let steps = plan_paste(&c, Side::Local, "/d", &names(&["a.txt"])).unwrap();
        assert_eq!(
            steps,
            [PasteStep::Copy {
                from: "/d/a.txt".into(),
                to: "/d/a copy.txt".into()
            }]
        );
    }

    #[test]
    fn cut_moves_skips_its_own_dir_and_refuses_collisions() {
        let c = clip(Side::Remote, ClipMode::Cut, &["/d/a", "/d/b"]);
        assert!(plan_paste(&c, Side::Remote, "/d", &names(&["a", "b"]))
            .unwrap()
            .is_empty());
        let steps = plan_paste(&c, Side::Remote, "/e", &[]).unwrap();
        assert_eq!(
            steps[0],
            PasteStep::Move {
                from: "/d/a".into(),
                to: "/e/a".into()
            }
        );
        assert!(plan_paste(&c, Side::Remote, "/e", &names(&["b"])).is_err());
    }

    #[test]
    fn folders_cannot_be_pasted_into_themselves() {
        let c = clip(Side::Local, ClipMode::Copy, &["/d/f"]);
        assert!(plan_paste(&c, Side::Local, "/d/f/sub", &[]).is_err());
        assert!(plan_paste(&c, Side::Local, "/d/fx", &[]).is_ok());
    }

    #[test]
    fn crossing_panes_transfers_copies_and_rejects_cut() {
        let copy = clip(Side::Local, ClipMode::Copy, &["/d/a"]);
        assert_eq!(
            plan_paste(&copy, Side::Remote, "/r", &[]).unwrap(),
            [PasteStep::Transfer {
                from: "/d/a".into()
            }]
        );
        let cut = clip(Side::Local, ClipMode::Cut, &["/d/a"]);
        assert!(plan_paste(&cut, Side::Remote, "/r", &[]).is_err());
    }
}
