// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Row click semantics and range selection over the visible rows.

/// Paths between the indices of `anchor` and `target` in `visible`
/// (inclusive, order-independent). Falls back to `[target]` if either path
/// isn't present (e.g. filtered out by a search query since the anchor was
/// set). Used by Shift-click range selection.
pub(crate) fn path_range(visible: &[String], anchor: &str, target: &str) -> Vec<String> {
    let ai = visible.iter().position(|p| p == anchor);
    let ti = visible.iter().position(|p| p == target);
    match (ai, ti) {
        (Some(a), Some(t)) => {
            let (lo, hi) = (a.min(t), a.max(t));
            visible[lo..=hi].to_vec()
        }
        _ => vec![target.to_string()],
    }
}

/// Paths at indices `[a, b]` (inclusive, order-independent) of `rows`
/// (path, is-`..`-row) pairs, skipping the synthetic `..` row. Used by
/// marquee-drag selection over the virtualised (index-addressed) row list.
pub(crate) fn rows_in_range(rows: &[(String, bool)], a: usize, b: usize) -> Vec<String> {
    let (lo, hi) = (a.min(b), a.max(b));
    rows.iter()
        .enumerate()
        .filter(|(i, (_, is_up))| *i >= lo && *i <= hi && !*is_up)
        .map(|(_, (p, _))| p.clone())
        .collect()
}

/// What a click on a file row does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RowClick {
    /// Replace the selection with this row (or focus `..`).
    Select,
    /// Cmd/Ctrl-click: toggle this row's membership.
    Toggle,
    /// Shift-click: extend the selection from the anchor.
    Extend,
    /// Double click: open the row.
    Open,
}

/// The click decision for a row. `..` can only be focused or opened, never
/// toggled into or ranged into a multi-selection.
pub(crate) fn row_click_action(
    click_count: usize,
    toggle: bool,
    extend: bool,
    is_parent_link: bool,
) -> RowClick {
    if click_count >= 2 {
        RowClick::Open
    } else if is_parent_link {
        RowClick::Select
    } else if toggle {
        RowClick::Toggle
    } else if extend {
        RowClick::Extend
    } else {
        RowClick::Select
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_range_spans_either_direction_and_falls_back() {
        let v = vec![
            "/a".to_string(),
            "/b".to_string(),
            "/c".to_string(),
            "/d".to_string(),
        ];
        assert_eq!(path_range(&v, "/b", "/d"), vec!["/b", "/c", "/d"]);
        // Shift-clicking back toward the anchor covers the same range.
        assert_eq!(path_range(&v, "/d", "/b"), vec!["/b", "/c", "/d"]);
        assert_eq!(path_range(&v, "/a", "/a"), vec!["/a"]);
        // Anchor no longer visible (e.g. filtered out) — fall back to just the target.
        assert_eq!(path_range(&v, "/missing", "/c"), vec!["/c"]);
    }

    #[test]
    fn rows_in_range_skips_the_up_row_and_spans_either_direction() {
        let rows = vec![
            ("/..".to_string(), true),
            ("/a".to_string(), false),
            ("/b".to_string(), false),
            ("/c".to_string(), false),
        ];
        assert_eq!(rows_in_range(&rows, 0, 2), vec!["/a", "/b"]);
        assert_eq!(rows_in_range(&rows, 2, 0), vec!["/a", "/b"]);
        assert_eq!(rows_in_range(&rows, 1, 1), vec!["/a"]);
    }

    #[test]
    fn row_click_requires_double_click_to_open() {
        assert_eq!(row_click_action(1, false, false, false), RowClick::Select);
        assert_eq!(row_click_action(2, false, false, false), RowClick::Open);
        assert_eq!(row_click_action(1, false, false, true), RowClick::Select);
        assert_eq!(row_click_action(2, false, false, true), RowClick::Open);
    }

    #[test]
    fn up_row_never_joins_a_multi_selection() {
        assert_eq!(row_click_action(1, true, false, true), RowClick::Select);
        assert_eq!(row_click_action(1, false, true, true), RowClick::Select);
        assert_eq!(row_click_action(1, true, false, false), RowClick::Toggle);
        assert_eq!(row_click_action(1, false, true, false), RowClick::Extend);
    }
}
