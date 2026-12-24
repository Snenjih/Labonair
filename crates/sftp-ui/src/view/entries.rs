// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Directory entries shown in a pane: model, sorting and time formatting.

use super::SftpColumn;
use crate::view::dialogs::perm_string_to_octal;
use labonair_sftp::RemoteEntry;

/// [`labonair_util::time::date_time`], or `—` for an unknown time.
pub(crate) fn format_epoch(secs: i64) -> String {
    if secs <= 0 {
        return "\u{2014}".to_string();
    }
    labonair_util::time::date_time(secs)
}

/// [`labonair_util::time::ago`], or `—` for an unknown time.
pub(crate) fn format_relative_epoch(secs: i64, now: i64) -> String {
    if secs <= 0 {
        return "\u{2014}".to_string();
    }
    labonair_util::time::ago(secs, now)
}

/// One directory entry, provider-agnostic (local or remote).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Entry {
    pub name: String,
    pub path: String,
    pub size: u64,
    pub modified_at: i64,
    /// Creation / birth time (UNIX seconds); `0` when the source doesn't
    /// expose it — always `0` over SFTP, best-effort for local entries.
    pub created_at: i64,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub symlink_target: Option<String>,
    /// 9-char permission string (remote only; empty for local).
    pub permissions: String,
    /// Synthetic `..` parent-navigation row — not a real listing entry.
    pub is_parent_link: bool,
}

impl Entry {
    pub(crate) fn from_remote(n: RemoteEntry) -> Self {
        Self {
            name: n.name,
            path: n.path,
            size: n.size,
            modified_at: n.modified_at,
            created_at: 0,
            is_dir: n.is_dir,
            is_symlink: n.is_symlink,
            symlink_target: n.symlink_target,
            permissions: n.permissions,
            is_parent_link: false,
        }
    }

    /// The synthetic `..` row that walks one directory up.
    pub(crate) fn parent_link(parent: String) -> Self {
        Self {
            name: "..".to_string(),
            path: parent,
            size: 0,
            modified_at: 0,
            created_at: 0,
            is_dir: true,
            is_symlink: false,
            symlink_target: None,
            permissions: String::new(),
            is_parent_link: true,
        }
    }
}

/// The column a pane's row list is sorted by. Mirrors [`SftpColumn`] plus a
/// `Name` variant (Name isn't a toggleable metadata column, so it isn't part
/// of `SftpColumn`, but it's the default/most common sort key).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SortKey {
    #[default]
    Name,
    Size,
    Modified,
    Created,
    Permissions,
    Type,
}

impl SortKey {
    pub(crate) fn from_column(col: SftpColumn) -> Self {
        match col {
            SftpColumn::Size => SortKey::Size,
            SftpColumn::Modified => SortKey::Modified,
            SftpColumn::Created => SortKey::Created,
            SftpColumn::Permissions => SortKey::Permissions,
            SftpColumn::Type => SortKey::Type,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SortDir {
    #[default]
    Asc,
    Desc,
}

impl SortDir {
    pub(crate) fn toggled(self) -> Self {
        match self {
            SortDir::Asc => SortDir::Desc,
            SortDir::Desc => SortDir::Asc,
        }
    }
}

/// The same classification the `Type` column cell displays: lowercased
/// extension, empty for directories/symlinks. Sorting uses this (not the
/// rendered "—" placeholder text) so the empty classification sorts first.
fn type_sort_key(e: &Entry) -> String {
    if e.is_dir || e.is_symlink {
        String::new()
    } else {
        e.name
            .rsplit_once('.')
            .map(|(_, ext)| ext.to_lowercase())
            .unwrap_or_default()
    }
}

/// Orders two entries by a single column/direction — the underlying value,
/// never the rendered display string (this matters for `Modified`/`Created`,
/// whose relative-time text like `"3m ago"` doesn't sort the way the epoch
/// does).
pub(crate) fn cmp_entries(a: &Entry, b: &Entry, col: SortKey, dir: SortDir) -> std::cmp::Ordering {
    let ord = match col {
        SortKey::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
        SortKey::Size => a.size.cmp(&b.size),
        SortKey::Modified => a.modified_at.cmp(&b.modified_at),
        SortKey::Created => a.created_at.cmp(&b.created_at),
        SortKey::Permissions => {
            perm_string_to_octal(&a.permissions).cmp(&perm_string_to_octal(&b.permissions))
        }
        SortKey::Type => type_sort_key(a).cmp(&type_sort_key(b)),
    };
    match dir {
        SortDir::Asc => ord,
        SortDir::Desc => ord.reverse(),
    }
}

/// Sorts entries dirs-first, then by the given column/direction. Dirs-first
/// applies to every column, not only `Name` — folders would otherwise
/// scatter among files when sorting by size/date/type (and a folder's `Size`
/// cell is always blank, making a pure numeric size sort meaningless for
/// them); this also reproduces the pre-existing default ordering exactly
/// when `col == Name, dir == Asc`.
pub(crate) fn sort_entries_by(entries: &mut [Entry], col: SortKey, dir: SortDir) {
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| cmp_entries(a, b, col, dir))
    });
}

/// Sorts entries dirs-first, then case-insensitively by name — the default
/// ordering. Thin wrapper over [`sort_entries_by`] kept for the load-time
/// call sites and existing tests.
pub(crate) fn sort_entries(entries: &mut [Entry]) {
    sort_entries_by(entries, SortKey::Name, SortDir::Asc);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sort_entries_dirs_first_then_case_insensitive() {
        let mk = |name: &str, is_dir: bool| Entry {
            name: name.to_string(),
            path: format!("/{name}"),
            size: 0,
            modified_at: 0,
            created_at: 0,
            is_dir,
            is_symlink: false,
            symlink_target: None,
            permissions: String::new(),
            is_parent_link: false,
        };
        let mut v = vec![
            mk("Zebra", false),
            mk("apple", false),
            mk("Mango", true),
            mk("banana", true),
        ];
        sort_entries(&mut v);
        let names: Vec<&str> = v.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["banana", "Mango", "apple", "Zebra"]);
    }

    #[test]
    fn sort_entries_by_size_keeps_dirs_first_and_respects_direction() {
        let mk = |name: &str, is_dir: bool, size: u64| Entry {
            name: name.to_string(),
            path: format!("/{name}"),
            size,
            modified_at: 0,
            created_at: 0,
            is_dir,
            is_symlink: false,
            symlink_target: None,
            permissions: String::new(),
            is_parent_link: false,
        };
        let mut v = vec![
            mk("big.txt", false, 300),
            mk("folder", true, 0),
            mk("small.txt", false, 10),
        ];
        sort_entries_by(&mut v, SortKey::Size, SortDir::Asc);
        let names: Vec<&str> = v.iter().map(|e| e.name.as_str()).collect();
        // Dirs-first still wins regardless of the sort column.
        assert_eq!(names, vec!["folder", "small.txt", "big.txt"]);

        sort_entries_by(&mut v, SortKey::Size, SortDir::Desc);
        let names: Vec<&str> = v.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["folder", "big.txt", "small.txt"]);
    }

    #[test]
    fn sort_entries_by_type_groups_extensions_and_dirs_have_no_extension() {
        let mk = |name: &str, is_dir: bool| Entry {
            name: name.to_string(),
            path: format!("/{name}"),
            size: 0,
            modified_at: 0,
            created_at: 0,
            is_dir,
            is_symlink: false,
            symlink_target: None,
            permissions: String::new(),
            is_parent_link: false,
        };
        let mut v = vec![mk("b.rs", false), mk("dir", true), mk("a.md", false)];
        sort_entries_by(&mut v, SortKey::Type, SortDir::Asc);
        let names: Vec<&str> = v.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["dir", "a.md", "b.rs"]);
    }

    #[test]
    fn format_epoch_known_value() {
        // 2021-01-01 00:00:00 UTC
        assert_eq!(format_epoch(1_609_459_200), "2021-01-01 00:00");
        assert_eq!(format_epoch(0), "\u{2014}");
    }

    #[test]
    fn relative_epoch_buckets() {
        let now = 1_000_000_000;
        assert_eq!(format_relative_epoch(0, now), "\u{2014}");
        assert_eq!(format_relative_epoch(now - 30, now), "just now");
        assert_eq!(format_relative_epoch(now - 120, now), "2m ago");
        assert_eq!(format_relative_epoch(now - 7_200, now), "2h ago");
        assert_eq!(format_relative_epoch(now - 3 * 86_400, now), "3d ago");
        // older than ~30d falls back to an absolute date
        assert_eq!(
            format_relative_epoch(now - 60 * 86_400, now),
            &format_epoch(now - 60 * 86_400)[..10]
        );
    }
}
