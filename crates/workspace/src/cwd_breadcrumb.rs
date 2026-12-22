// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Pure path helpers for the statusbar CWD breadcrumb.
//!
//! The interactive rendering lives in the Workspace-owned statusbar view;
//! everything testable is kept as pure helpers here.

/// What the breadcrumb describes for the active tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActiveLocation {
    File(String),
    Terminal { cwd: String, remote: bool },
    Sftp(labonair_sftp_ui::SftpLocation),
}

impl ActiveLocation {
    /// The directory the breadcrumb segments lead to.
    pub fn dir(&self) -> String {
        match self {
            Self::File(path) => dirname(path),
            Self::Terminal { cwd, .. } => cwd.clone(),
            Self::Sftp(location) => location.path.clone(),
        }
    }

    /// The trailing non-navigable file name, for file locations.
    pub fn leaf(&self) -> Option<String> {
        match self {
            Self::File(path) => Some(basename(path).to_string()),
            _ => None,
        }
    }

    /// Whether paths live on a remote host (no local home collapse, no local
    /// directory listing).
    pub fn is_remote(&self) -> bool {
        match self {
            Self::File(_) => false,
            Self::Terminal { remote, .. } => *remote,
            Self::Sftp(location) => location.remote,
        }
    }

    /// Segments for [`Self::dir`], collapsing `local_home` only for local paths.
    pub fn segments(&self, local_home: Option<&str>) -> Vec<Segment> {
        let home = if self.is_remote() { None } else { local_home };
        segments_from_cwd(&self.dir(), home)
    }
}

/// One breadcrumb segment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    pub label: String,
    pub full_path: String,
    pub is_home: bool,
}

/// `relativePath(from, to)` — POSIX-style, `..` walk-up + walk-down, `"."` when
/// equal.
pub fn relative_path(from: &str, to: &str) -> String {
    let from_parts: Vec<&str> = from.split('/').filter(|s| !s.is_empty()).collect();
    let to_parts: Vec<&str> = to.split('/').filter(|s| !s.is_empty()).collect();
    let mut i = 0;
    while i < from_parts.len() && i < to_parts.len() && from_parts[i] == to_parts[i] {
        i += 1;
    }
    let ups = from_parts.len() - i;
    let mut out: Vec<&str> = vec![".."; ups];
    out.extend_from_slice(&to_parts[i..]);
    if out.is_empty() {
        ".".to_string()
    } else {
        out.join("/")
    }
}

/// `segmentsFromCwd(cwd, home)` — the first segment is `~`/home or `/`, then one
/// clickable segment per path component with its accumulated absolute path.
pub fn segments_from_cwd(cwd: &str, home: Option<&str>) -> Vec<Segment> {
    let home_match =
        home.filter(|h| !h.is_empty() && (cwd == *h || cwd.starts_with(&format!("{h}/"))));
    let tail = if let Some(h) = home_match {
        cwd[h.len()..].trim_start_matches('/').to_string()
    } else {
        cwd.trim_start_matches('/').to_string()
    };
    let parts: Vec<&str> = if tail.is_empty() {
        Vec::new()
    } else {
        tail.split('/').filter(|s| !s.is_empty()).collect()
    };

    let mut segments = Vec::new();
    if let Some(h) = home_match {
        segments.push(Segment {
            label: "~".to_string(),
            full_path: h.to_string(),
            is_home: true,
        });
    } else {
        segments.push(Segment {
            label: "/".to_string(),
            full_path: "/".to_string(),
            is_home: false,
        });
    }

    let mut acc = segments[0].full_path.clone();
    for part in parts {
        acc = if acc == "/" {
            format!("/{part}")
        } else {
            format!("{acc}/{part}")
        };
        segments.push(Segment {
            label: part.to_string(),
            full_path: acc.clone(),
            is_home: false,
        });
    }
    segments
}

pub fn dirname(path: &str) -> String {
    match path.rfind('/') {
        Some(0) | None => "/".to_string(),
        Some(i) => path[..i].to_string(),
    }
}

pub fn basename(path: &str) -> &str {
    match path.rfind('/') {
        Some(i) => &path[i + 1..],
        None => path,
    }
}

/// The fs-provider identity the breadcrumb browses through: `"local"` or
/// `"ssh:<hostId>"`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderId(pub String);

/// `{hostId, sessionId}` identifying the SSH session backing the active pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteTarget {
    pub host_id: String,
    pub session_id: String,
}

pub fn resolve_provider(remote: Option<&RemoteTarget>) -> ProviderId {
    match remote {
        Some(t) => ProviderId(format!("ssh:{}", t.host_id)),
        None => ProviderId("local".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_path_matches_reference() {
        assert_eq!(relative_path("/a/b/c", "/a/b/c"), ".");
        assert_eq!(relative_path("/a/b/c", "/a/b"), "..");
        assert_eq!(relative_path("/a/b/c", "/a/b/d"), "../d");
        assert_eq!(relative_path("/a/b", "/a/b/c/d"), "c/d");
        assert_eq!(relative_path("/a/b/c", "/x/y"), "../../../x/y");
    }

    #[test]
    fn segments_with_home_collapse() {
        let s = segments_from_cwd("/home/nik/dev/proj", Some("/home/nik"));
        assert_eq!(s.len(), 3);
        assert_eq!(s[0].label, "~");
        assert!(s[0].is_home);
        assert_eq!(s[0].full_path, "/home/nik");
        assert_eq!(s[1].label, "dev");
        assert_eq!(s[1].full_path, "/home/nik/dev");
        assert_eq!(s[2].full_path, "/home/nik/dev/proj");
    }

    #[test]
    fn segments_at_home_root() {
        let s = segments_from_cwd("/home/nik", Some("/home/nik"));
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].label, "~");
    }

    #[test]
    fn segments_absolute_no_home() {
        let s = segments_from_cwd("/usr/local/bin", None);
        assert_eq!(s.len(), 4);
        assert_eq!(s[0].label, "/");
        assert_eq!(s[0].full_path, "/");
        assert_eq!(s[1].full_path, "/usr");
        assert_eq!(s[3].full_path, "/usr/local/bin");
    }

    #[test]
    fn segments_root() {
        let s = segments_from_cwd("/", None);
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].label, "/");
    }

    #[test]
    fn sftp_remote_location_skips_home_collapse() {
        use labonair_sftp_ui::{SftpLocation, SftpSide};
        let remote = ActiveLocation::Sftp(SftpLocation {
            side: SftpSide::Remote,
            path: "/home/nik/dev".into(),
            remote: true,
        });
        let segments = remote.segments(Some("/home/nik"));
        assert_eq!(segments[0].label, "/");
        assert_eq!(segments.last().unwrap().full_path, "/home/nik/dev");
        assert!(remote.is_remote());
        let local = ActiveLocation::Sftp(SftpLocation {
            side: SftpSide::Local,
            path: "/home/nik/dev".into(),
            remote: false,
        });
        assert!(local.segments(Some("/home/nik"))[0].is_home);
    }

    #[test]
    fn file_location_splits_dir_and_leaf() {
        let file = ActiveLocation::File("/a/b/c.txt".into());
        assert_eq!(file.dir(), "/a/b");
        assert_eq!(file.leaf().as_deref(), Some("c.txt"));
        let term = ActiveLocation::Terminal {
            cwd: "/x".into(),
            remote: true,
        };
        assert_eq!(term.leaf(), None);
    }

    #[test]
    fn dirname_basename() {
        assert_eq!(dirname("/a/b/c.txt"), "/a/b");
        assert_eq!(dirname("/a"), "/");
        assert_eq!(dirname("a"), "/");
        assert_eq!(basename("/a/b/c.txt"), "c.txt");
        assert_eq!(basename("foo"), "foo");
    }

    #[test]
    fn resolve_provider_local_vs_remote() {
        assert_eq!(resolve_provider(None).0, "local");
        let t = RemoteTarget {
            host_id: "host-1".into(),
            session_id: "explorer:host-1".into(),
        };
        assert_eq!(resolve_provider(Some(&t)).0, "ssh:host-1");
        // Same local id for None twice.
        assert_eq!(resolve_provider(None), resolve_provider(None));
    }
}
