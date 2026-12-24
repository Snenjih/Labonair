// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! POSIX path arithmetic and entry-name validation for the browser panes.

use crate::view::Side;

/// Parent of a POSIX path. `/` and `""` map to `/`; a single-segment absolute
/// path maps to `/`.
pub(crate) fn parent_path(p: &str) -> String {
    if p == "/" || p.is_empty() {
        return "/".to_string();
    }
    let trimmed = p.strip_suffix('/').unwrap_or(p);
    match trimmed.rfind('/') {
        Some(0) | None => "/".to_string(),
        Some(i) => trimmed[..i].to_string(),
    }
}

/// Joins `dir` and `name` with exactly one separator.
pub(crate) fn join_path(dir: &str, name: &str) -> String {
    if dir.ends_with('/') {
        format!("{dir}{name}")
    } else {
        format!("{dir}/{name}")
    }
}

/// Splits an absolute POSIX-style path into breadcrumb `(label, path)`
/// segments, root first — clicking a segment navigates to its `path`.
pub(crate) fn path_segments(path: &str) -> Vec<(String, String)> {
    let mut segments = vec![("/".to_string(), "/".to_string())];
    let mut acc = String::new();
    for part in path.split('/').filter(|s| !s.is_empty()) {
        acc.push('/');
        acc.push_str(part);
        segments.push((part.to_string(), acc.clone()));
    }
    segments
}

/// Trims and rejects empty / `.` / `..` / names containing a path separator.
/// Returns `None` when the name is invalid: the SFTP panes never create nested
/// chains inline.
pub(crate) fn sanitize_entry_name(raw: &str) -> Option<String> {
    let t = raw.trim();
    if t.is_empty() || t == "." || t == ".." {
        return None;
    }
    if t.contains('/') || t.contains('\\') {
        return None;
    }
    Some(t.to_string())
}

/// Whether `path` on `side` has no parent to walk up to.
pub(crate) fn is_filesystem_root(side: Side, path: &str) -> bool {
    match side {
        Side::Local => std::path::Path::new(path).parent().is_none(),
        Side::Remote => parent_path(path) == path,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::Side;

    #[test]
    fn parent_path_cases() {
        assert_eq!(parent_path("/"), "/");
        assert_eq!(parent_path(""), "/");
        assert_eq!(parent_path("/a"), "/");
        assert_eq!(parent_path("/a/b/c"), "/a/b");
        assert_eq!(parent_path("/a/b/"), "/a");
    }

    #[test]
    fn join_path_single_separator() {
        assert_eq!(join_path("/a", "b"), "/a/b");
        assert_eq!(join_path("/a/", "b"), "/a/b");
        assert_eq!(join_path("/", "b"), "/b");
    }

    #[test]
    fn path_segments_builds_breadcrumb_chain() {
        assert_eq!(path_segments("/"), vec![("/".to_string(), "/".to_string())]);
        assert_eq!(
            path_segments("/Users/foo"),
            vec![
                ("/".to_string(), "/".to_string()),
                ("Users".to_string(), "/Users".to_string()),
                ("foo".to_string(), "/Users/foo".to_string()),
            ]
        );
        assert_eq!(
            path_segments("/a/b/"),
            vec![
                ("/".to_string(), "/".to_string()),
                ("a".to_string(), "/a".to_string()),
                ("b".to_string(), "/a/b".to_string()),
            ],
            "trailing slash doesn't produce an empty trailing segment"
        );
    }

    #[test]
    fn sanitize_rejects_bad_names() {
        assert_eq!(sanitize_entry_name("  foo "), Some("foo".to_string()));
        assert_eq!(sanitize_entry_name(""), None);
        assert_eq!(sanitize_entry_name("."), None);
        assert_eq!(sanitize_entry_name(".."), None);
        assert_eq!(sanitize_entry_name("a/b"), None);
        assert_eq!(sanitize_entry_name("a\\b"), None);
    }

    #[test]
    fn filesystem_root_detection() {
        assert!(is_filesystem_root(Side::Remote, "/"));
        assert!(!is_filesystem_root(Side::Remote, "/etc"));
        assert!(is_filesystem_root(Side::Local, "/"));
        assert!(!is_filesystem_root(Side::Local, "/Users/x"));
    }
}
