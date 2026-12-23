// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Pure graph layout, colours, ref classification and numstat parsing.

use super::*;

/// Theme chart colour for a graph lane.
pub(super) fn lane_color(color_index: usize, charts: &[Hsla; 5]) -> Hsla {
    charts[color_index % charts.len()]
}

/// Deterministic theme chart colour for an author name.
pub(super) fn avatar_color(name: &str, charts: &[Hsla; 5]) -> Hsla {
    let mut hash: u32 = 0;
    for b in name.bytes() {
        hash = hash.wrapping_mul(31).wrapping_add(b as u32) & 0xffff;
    }
    charts[(hash % charts.len() as u32) as usize]
}

/// One/two-letter initials for an author name.
pub fn initials(name: &str) -> String {
    let parts: Vec<&str> = name.split_whitespace().collect();
    match parts.as_slice() {
        [] => "?".to_string(),
        [one] => one
            .chars()
            .next()
            .unwrap_or('?')
            .to_ascii_uppercase()
            .to_string(),
        _ => {
            let f = parts[0].chars().next().unwrap_or('?').to_ascii_uppercase();
            let l = parts[parts.len() - 1]
                .chars()
                .next()
                .unwrap_or('?')
                .to_ascii_uppercase();
            format!("{f}{l}")
        }
    }
}

pub(super) fn file_history_query(path: &str) -> Result<(String, String), String> {
    let file = Path::new(path);
    if !file.is_absolute() {
        return Err("file history requires an absolute file path".to_string());
    }
    let Some(parent) = file.parent() else {
        return Err("file history path has no parent directory".to_string());
    };
    let Some(name) = file.file_name() else {
        return Err("file history path does not name a file".to_string());
    };
    Ok((
        parent.to_string_lossy().into_owned(),
        name.to_string_lossy().into_owned(),
    ))
}

// ── graph layout ───────────────────────────────────────────────────────────

/// A graph edge drawn on the top or bottom half of a commit row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GraphEdge {
    /// A lane passing straight through this row.
    Straight { lane: usize, color_index: usize },
    /// An incoming merge: a lane above that expected this commit collapses
    /// into the commit's own lane.
    Merge {
        from_lane: usize,
        to_lane: usize,
        color_index: usize,
    },
    /// An outgoing branch: an extra parent fans out into a new lane below.
    Branch {
        from_lane: usize,
        to_lane: usize,
        color_index: usize,
    },
}

/// A commit decorated with its graph position.
#[derive(Debug, Clone)]
pub struct LayoutCommit {
    pub info: CommitInfo,
    pub row: usize,
    pub lane: usize,
    pub color_index: usize,
    pub lane_count: usize,
    pub top_edges: Vec<GraphEdge>,
    pub bottom_edges: Vec<GraphEdge>,
}

pub(super) fn first_free_slot(lanes: &[Option<String>]) -> usize {
    lanes
        .iter()
        .position(Option::is_none)
        .unwrap_or(lanes.len())
}

pub(super) fn trim_trailing(lanes: &mut Vec<Option<String>>) {
    while matches!(lanes.last(), Some(None)) {
        lanes.pop();
    }
}

/// Lane-assignment sweep.
///
/// `commits` must be topologically ordered newest-first (as `git log` emits).
pub fn build_graph_layout(commits: &[CommitInfo]) -> Vec<LayoutCommit> {
    let mut lanes: Vec<Option<String>> = Vec::new();
    let mut lane_map: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut result = Vec::with_capacity(commits.len());

    for (row, commit) in commits.iter().enumerate() {
        // Lanes currently expecting this commit (merge targets).
        let claiming: Vec<usize> = lanes
            .iter()
            .enumerate()
            .filter(|(_, v)| v.as_deref() == Some(commit.hash.as_str()))
            .map(|(i, _)| i)
            .collect();

        let lane = if let Some(&first) = claiming.first() {
            first
        } else {
            let l = first_free_slot(&lanes);
            if l == lanes.len() {
                lanes.push(None);
            }
            l
        };

        let lanes_before = lanes.clone();
        let mut top_edges: Vec<GraphEdge> = Vec::new();
        for (i, v) in lanes_before.iter().enumerate() {
            let Some(v) = v else { continue };
            if v == &commit.hash && i != lane {
                top_edges.push(GraphEdge::Merge {
                    from_lane: i,
                    to_lane: lane,
                    color_index: i % 8,
                });
            } else {
                top_edges.push(GraphEdge::Straight {
                    lane: i,
                    color_index: i % 8,
                });
            }
        }

        // Consume all claiming lanes; reset a fresh allocation too.
        for &idx in &claiming {
            if let Some(prev) = lanes[idx].take() {
                lane_map.remove(&prev);
            }
        }
        if claiming.is_empty() {
            lanes[lane] = None;
        }

        let parents = &commit.parent_hashes;
        let mut bottom_edges: Vec<GraphEdge> = Vec::new();

        if !parents.is_empty() {
            lanes[lane] = Some(parents[0].clone());
            lane_map.insert(parents[0].clone(), lane);

            for parent_hash in parents.iter().skip(1) {
                let parent_lane = if let Some(&pl) = lane_map.get(parent_hash) {
                    pl
                } else {
                    let pl = first_free_slot(&lanes);
                    if pl == lanes.len() {
                        lanes.push(None);
                    }
                    lanes[pl] = Some(parent_hash.clone());
                    lane_map.insert(parent_hash.clone(), pl);
                    pl
                };
                if parent_lane != lane {
                    bottom_edges.push(GraphEdge::Branch {
                        from_lane: lane,
                        to_lane: parent_lane,
                        color_index: parent_lane % 8,
                    });
                }
            }
        }

        let branch_targets: std::collections::HashSet<usize> = bottom_edges
            .iter()
            .filter_map(|e| match e {
                GraphEdge::Branch { to_lane, .. } => Some(*to_lane),
                _ => None,
            })
            .collect();
        for (i, v) in lanes.iter().enumerate() {
            if v.is_none() || branch_targets.contains(&i) {
                continue;
            }
            bottom_edges.push(GraphEdge::Straight {
                lane: i,
                color_index: i % 8,
            });
        }

        trim_trailing(&mut lanes);

        let lane_count = lanes_before.len().max(lanes.len()).max(lane + 1);

        result.push(LayoutCommit {
            info: commit.clone(),
            row,
            lane,
            color_index: lane % 8,
            lane_count,
            top_edges,
            bottom_edges,
        });
    }

    result
}

// ── pure helpers ───────────────────────────────────────────────────────────

/// First-page size (smaller for remote).
pub fn initial_graph_page_size(session_id: Option<&str>) -> u32 {
    if session_id.is_some() {
        200
    } else {
        500
    }
}

/// One `git show --numstat` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileStat {
    pub path: String,
    pub added: u32,
    pub removed: u32,
}

/// Parse `additions\tdeletions\tpath` lines. Binary files (`-`) count as zero.
pub fn parse_numstat(raw: &str) -> Vec<FileStat> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let line = line.trim_end_matches('\r');
        if line.trim().is_empty() {
            continue;
        }
        let parts: Vec<&str> = line.split('\t').collect();
        if parts.len() < 3 {
            continue;
        }
        let added = if parts[0] == "-" {
            0
        } else {
            parts[0].trim().parse().unwrap_or(0)
        };
        let removed = if parts[1] == "-" {
            0
        } else {
            parts[1].trim().parse().unwrap_or(0)
        };
        let path = parts[2..].join("\t");
        if !path.is_empty() {
            out.push(FileStat {
                path,
                added,
                removed,
            });
        }
    }
    out
}

/// Whether a backend error means "there is no repository here" (vs. a real
/// failure).
pub fn is_no_repo_error(err: &str) -> bool {
    let l = err.to_lowercase();
    l.contains("not a git repo")
        || l.contains("not a git repository")
        || l.contains("does not have any commits")
        || l.contains("no such file or directory")
        || l.contains("repository not found")
        || (l.contains("fatal") && l.contains("git"))
}

/// [`labonair_util::time::date_short`], or `—` for an unknown time.
pub fn format_commit_date(secs: i64) -> String {
    if secs <= 0 {
        return "\u{2014}".to_string();
    }
    labonair_util::time::date_short(secs)
}

/// Ref-badge classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefKind {
    Tag,
    Remote,
    Local,
}

/// Local conventional-branch prefixes that must NOT be mistaken for a remote.
pub(super) const LOCAL_BRANCH_PREFIXES: [&str; 8] = [
    "feat/",
    "fix/",
    "chore/",
    "refactor/",
    "docs/",
    "test/",
    "perf/",
    "ci/",
];

pub fn classify_ref(r: &str) -> RefKind {
    let bytes = r.as_bytes();
    if bytes.first() == Some(&b'v') && bytes.get(1).is_some_and(u8::is_ascii_digit) {
        return RefKind::Tag;
    }
    if r.starts_with("origin/") || r.starts_with("upstream/") {
        return RefKind::Remote;
    }
    if let Some(slash) = r.find('/') {
        let prefix = &r[..=slash];
        let head_is_slug = r[..slash]
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-');
        if head_is_slug && !LOCAL_BRANCH_PREFIXES.contains(&prefix) {
            return RefKind::Remote;
        }
    }
    RefKind::Local
}
