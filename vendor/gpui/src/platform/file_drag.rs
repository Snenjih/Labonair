// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Outgoing OS file drags: the typed request a window hands to the platform
//! to start a drag session that drops files into other applications.

use std::path::{Path, PathBuf};

/// Materialises a promised file or directory tree at the destination the drop
/// target chose. Runs on a platform worker thread, never the main thread.
pub type FilePromiseProvider = Box<dyn FnOnce(&Path) -> Result<(), String> + Send + 'static>;

/// What a promise materialises; decides the drag's content type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilePromiseKind {
    /// The provider writes a single file at the destination path.
    File,
    /// The provider writes a directory tree rooted at the destination path.
    Directory,
}

/// Why a [`FileDragRequest`] or a drag start was rejected.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum FileDragError {
    /// The request contains no items.
    #[error("a file drag needs at least one item")]
    Empty,
    /// A promise name is empty or not a single path component.
    #[error("invalid promised file name {0:?}: it must be one non-empty path component")]
    InvalidFileName(String),
    /// A local drag item is not an absolute path.
    #[error("local drag path {0:?} is not absolute")]
    RelativePath(PathBuf),
    /// The platform has no outgoing file drag support.
    #[error("outgoing file drags are not supported on this platform")]
    Unsupported,
    /// No mouse-down or mouse-drag event is being handled, so the OS cannot
    /// start a drag session.
    #[error("a file drag can only start while handling a mouse down or drag event")]
    NoMouseEvent,
}

/// A file the drop target receives by copying an existing local path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalFileDragItem(PathBuf);

impl LocalFileDragItem {
    /// Wraps an absolute path to an existing file or directory.
    pub fn new(path: impl Into<PathBuf>) -> Result<Self, FileDragError> {
        let path = path.into();
        if path.is_absolute() {
            Ok(Self(path))
        } else {
            Err(FileDragError::RelativePath(path))
        }
    }

    /// The absolute source path.
    pub fn path(&self) -> &Path {
        &self.0
    }
}

/// A file that does not exist yet: the drop target picks the destination and
/// the provider writes it there.
pub struct FilePromise {
    file_name: String,
    kind: FilePromiseKind,
    provider: FilePromiseProvider,
}

impl FilePromise {
    /// `file_name` is the name offered to the drop target; it must be a single
    /// path component.
    pub fn new(
        file_name: impl Into<String>,
        kind: FilePromiseKind,
        provider: impl FnOnce(&Path) -> Result<(), String> + Send + 'static,
    ) -> Result<Self, FileDragError> {
        let file_name = file_name.into();
        let mut components = Path::new(&file_name).components();
        let is_single_normal = matches!(
            (components.next(), components.next()),
            (Some(std::path::Component::Normal(_)), None)
        );
        if !is_single_normal || file_name.contains('/') || file_name.contains('\0') {
            return Err(FileDragError::InvalidFileName(file_name));
        }
        Ok(Self {
            file_name,
            kind,
            provider: Box::new(provider),
        })
    }

    /// The name offered to the drop target.
    pub fn file_name(&self) -> &str {
        &self.file_name
    }

    /// Whether the provider writes a file or a directory tree.
    pub fn kind(&self) -> FilePromiseKind {
        self.kind
    }

    /// Splits the promise into the parts the platform consumes.
    pub fn into_parts(self) -> (String, FilePromiseKind, FilePromiseProvider) {
        (self.file_name, self.kind, self.provider)
    }
}

/// One entry of a file drag.
pub enum FileDragItem {
    /// An existing local file, copied by the drop target.
    Local(LocalFileDragItem),
    /// A file materialised on demand.
    Promise(FilePromise),
}

/// A non-empty set of items to drag out of a window.
pub struct FileDragRequest {
    items: Vec<FileDragItem>,
}

impl FileDragRequest {
    /// Rejects an empty item list.
    pub fn new(items: Vec<FileDragItem>) -> Result<Self, FileDragError> {
        if items.is_empty() {
            return Err(FileDragError::Empty);
        }
        Ok(Self { items })
    }

    /// The items in drag order.
    pub fn into_items(self) -> Vec<FileDragItem> {
        self.items
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok_provider(_: &Path) -> Result<(), String> {
        Ok(())
    }

    #[test]
    fn empty_request_is_rejected() {
        assert_eq!(
            FileDragRequest::new(Vec::new()).err(),
            Some(FileDragError::Empty)
        );
    }

    #[test]
    fn local_item_requires_absolute_path() {
        assert_eq!(
            LocalFileDragItem::new("a/b").err(),
            Some(FileDragError::RelativePath(PathBuf::from("a/b")))
        );
        assert!(LocalFileDragItem::new("/a/b").is_ok());
    }

    #[test]
    fn promise_name_must_be_one_component() {
        for bad in ["", ".", "..", "a/b", "/a", "a\0b"] {
            assert_eq!(
                FilePromise::new(bad, FilePromiseKind::File, ok_provider).err(),
                Some(FileDragError::InvalidFileName(bad.to_string())),
                "{bad:?}"
            );
        }
        let promise = FilePromise::new("report.txt", FilePromiseKind::File, ok_provider).unwrap();
        assert_eq!(promise.file_name(), "report.txt");
    }

    #[test]
    fn request_keeps_item_order() {
        let items = vec![
            FileDragItem::Local(LocalFileDragItem::new("/x").unwrap()),
            FileDragItem::Promise(
                FilePromise::new("y", FilePromiseKind::Directory, ok_provider).unwrap(),
            ),
        ];
        let items = FileDragRequest::new(items).unwrap().into_items();
        assert!(matches!(items[0], FileDragItem::Local(_)));
        assert!(matches!(items[1], FileDragItem::Promise(_)));
    }
}
