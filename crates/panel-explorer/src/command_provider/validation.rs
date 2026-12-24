// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Local path validation and error mapping for explorer operations.

use super::*;

pub(super) fn validate_local_directory(root: &Path, directory: &Path) -> Result<(), CommandError> {
    let canonical_root = std::fs::canonicalize(root).map_err(map_io_error)?;
    let canonical_directory = std::fs::canonicalize(directory).map_err(map_io_error)?;
    if !canonical_directory.starts_with(&canonical_root) {
        return Err(CommandError::bad_args(
            "directory escapes the Explorer root",
        ));
    }
    if !canonical_directory.is_dir() {
        return Err(CommandError::bad_args("destination must be a directory"));
    }
    Ok(())
}

pub(super) fn validate_local_entry(root: &Path, entry: &Path) -> Result<(), CommandError> {
    resolve_local_entry(root, entry).map(|_| ())
}

pub(super) fn resolve_local_entry(root: &Path, entry: &Path) -> Result<PathBuf, CommandError> {
    let canonical_root = std::fs::canonicalize(root).map_err(map_io_error)?;
    let canonical_entry = std::fs::canonicalize(entry).map_err(map_io_error)?;
    if !canonical_entry.starts_with(&canonical_root) {
        return Err(CommandError::bad_args("path escapes the Explorer root"));
    }
    Ok(canonical_entry)
}

pub(super) fn map_operation_error(message: String) -> CommandError {
    let lower = message.to_ascii_lowercase();
    if lower.contains("not found") || lower.contains("no such file") {
        CommandError::no_target(message)
    } else if lower.contains("already exists") || lower.contains("exist") {
        CommandError::failed(message)
    } else if lower.contains("permission denied") || lower.contains("access denied") {
        CommandError::denied(message)
    } else {
        CommandError::failed(message)
    }
}

pub(super) fn map_io_error(error: std::io::Error) -> CommandError {
    match error.kind() {
        std::io::ErrorKind::NotFound => CommandError::no_target(error.to_string()),
        std::io::ErrorKind::PermissionDenied => CommandError::denied(error.to_string()),
        std::io::ErrorKind::AlreadyExists => CommandError::failed(error.to_string()),
        _ => CommandError::failed(error.to_string()),
    }
}
