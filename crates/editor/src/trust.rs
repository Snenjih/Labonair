// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The user's answers to "do you trust this project?" (ADR 0015).
//!
//! Kept in one app-owned file keyed by canonical folder, so a project cannot
//! grant itself trust. The file is read on every query because several app
//! processes share it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

type Decisions = BTreeMap<PathBuf, bool>;

pub(crate) struct TrustStore {
    file: PathBuf,
}

impl TrustStore {
    pub(crate) fn new(file: PathBuf) -> Self {
        Self { file }
    }

    /// Only a missing file means "no answers yet". Anything else that cannot be
    /// read is an error, so refusals are never forgotten or overwritten.
    pub(crate) fn load(&self) -> std::io::Result<Decisions> {
        let raw = match std::fs::read(&self.file) {
            Ok(raw) => raw,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Decisions::new())
            }
            Err(error) => return Err(self.unreadable(error.kind(), &error)),
        };
        serde_json::from_slice(&raw)
            .map_err(|error| self.unreadable(std::io::ErrorKind::InvalidData, &error))
    }

    fn unreadable(
        &self,
        kind: std::io::ErrorKind,
        cause: &dyn std::fmt::Display,
    ) -> std::io::Error {
        let file = self.file.display();
        std::io::Error::new(kind, format!("cannot read {file}: {cause}"))
    }

    /// The canonical form of `folder` if it is a local directory the user has
    /// not answered for yet.
    pub(crate) fn undecided(&self, folder: &Path) -> Option<PathBuf> {
        let folder = folder.canonicalize().ok().filter(|dir| dir.is_dir())?;
        (!self.load().ok()?.contains_key(&folder)).then_some(folder)
    }

    pub(crate) fn decide(&self, folder: &Path, trusted: bool) -> std::io::Result<()> {
        let mut decisions = self.load()?;
        decisions.insert(folder.canonicalize()?, trusted);
        if let Some(dir) = self.file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let raw = serde_json::to_vec_pretty(&decisions)?;
        labonair_util::fs::atomic_write(&self.file, &raw, Some(0o600))
    }

    /// The most specific folder containing `path` that is either decided or an
    /// open project awaiting its answer.
    pub(crate) fn governing(
        &self,
        path: &Path,
        open: &[PathBuf],
    ) -> std::io::Result<Option<(PathBuf, Option<bool>)>> {
        let decisions = self.load()?;
        let open = open.iter().filter_map(|folder| folder.canonicalize().ok());
        let folder = decisions
            .keys()
            .cloned()
            .chain(open)
            .filter(|folder| path.starts_with(folder))
            .max_by_key(|folder| folder.components().count());
        Ok(folder.map(|folder| {
            let decision = decisions.get(&folder).copied();
            (folder, decision)
        }))
    }
}
