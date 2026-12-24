// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Target resolution and argument parsing shared by the explorer command handlers.

use super::*;

pub(super) fn resolve_target(
    explorer: &ExplorerView,
    args: &Value,
    cx: &App,
) -> Result<ExplorerRootTarget, CommandError> {
    let active_root = explorer.model.root.clone();
    let root = match string_arg(args, "root") {
        Some(root) => PathBuf::from(root),
        None => active_root
            .clone()
            .ok_or_else(|| CommandError::unavailable("no Explorer root is available"))?,
    };
    if !root.is_absolute() {
        return Err(CommandError::bad_args("`root` must be an absolute path"));
    }
    let root = normalize_path(&root)?;
    let host = string_arg(args, "host");
    let has_host = host.is_some();
    let remote = match host {
        Some(host) if host.trim().is_empty() => {
            return Err(CommandError::bad_args("`host` must not be empty"));
        }
        Some(host) => Some(RemoteExplorerTarget {
            session_id: explorer
                .host
                .remote_session_for_host(&host, cx)
                .ok_or_else(|| CommandError::unavailable("the SSH host has no active session"))?,
            host_id: host,
        }),
        None if active_root.as_ref() == Some(&root) => explorer.model.remote_target.clone(),
        None => None,
    };
    if remote.is_some() && !has_host {
        return Err(CommandError::bad_args(
            "`host` is required for a remote Explorer root",
        ));
    }
    Ok(ExplorerRootTarget {
        path: root.to_string_lossy().into_owned(),
        remote,
    })
}

pub(super) fn normalize_path(path: &Path) -> Result<PathBuf, CommandError> {
    if !path.is_absolute() {
        return Err(CommandError::bad_args(
            "paths must be absolute or root-relative",
        ));
    }
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => normalized.push(prefix.as_os_str()),
            Component::RootDir => normalized.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            Component::Normal(part) => normalized.push(part),
        }
    }
    Ok(normalized)
}

pub(super) fn path_arg(args: &Value, name: &str, root: &Path) -> Result<PathBuf, CommandError> {
    let value = string_arg(args, name)
        .ok_or_else(|| CommandError::bad_args(format!("`{name}` must be a string")))?;
    let path = PathBuf::from(value);
    let path = if path.is_absolute() {
        normalize_path(&path)?
    } else {
        normalize_path(&root.join(path))?
    };
    if !path.starts_with(root) {
        return Err(CommandError::bad_args(format!(
            "`{name}` must stay under the root"
        )));
    }
    Ok(path)
}

pub(super) fn path_list(
    args: &Value,
    root: &Path,
    name: &str,
) -> Result<Vec<PathBuf>, CommandError> {
    let values = args
        .get(name)
        .and_then(Value::as_array)
        .ok_or_else(|| CommandError::bad_args(format!("`{name}` must be an array")))?;
    values
        .iter()
        .map(|value| {
            let path = value.as_str().ok_or_else(|| {
                CommandError::bad_args(format!("`{name}` entries must be strings"))
            })?;
            path_arg(&json!({"path": path}), "path", root)
        })
        .collect()
}

pub(super) fn descendant_path_arg(
    args: &Value,
    name: &str,
    root: &Path,
) -> Result<PathBuf, CommandError> {
    let path = path_arg(args, name, root)?;
    if path == root {
        return Err(CommandError::bad_args(format!(
            "`{name}` must be below the Explorer root"
        )));
    }
    Ok(path)
}

pub(super) fn descendant_path_list(
    args: &Value,
    root: &Path,
    name: &str,
) -> Result<Vec<PathBuf>, CommandError> {
    let paths = path_list(args, root, name)?;
    if paths.iter().any(|path| path == root) {
        return Err(CommandError::bad_args(format!(
            "`{name}` entries must be below the Explorer root"
        )));
    }
    Ok(paths)
}

pub(super) fn path_components(path: &Path) -> VecDeque<String> {
    path.components()
        .filter_map(|component| match component {
            Component::Normal(value) => Some(value.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect()
}

pub(crate) async fn resolve_remote_root(
    service: &dyn labonair_explorer_host::RemoteExplorerService,
    session_id: &str,
    root: &Path,
) -> Result<PathBuf, CommandError> {
    let root = normalize_path(root)?;
    walk_remote_path(service, session_id, Path::new("/"), &root, true, None).await
}

pub(crate) async fn resolve_remote_path(
    service: &dyn labonair_explorer_host::RemoteExplorerService,
    session_id: &str,
    canonical_root: &Path,
    root: &Path,
    path: &Path,
    follow_leaf: bool,
) -> Result<PathBuf, CommandError> {
    if !path.starts_with(root) {
        return Err(CommandError::bad_args("path escapes the Explorer root"));
    }
    let relative = path
        .strip_prefix(root)
        .map_err(|_| CommandError::bad_args("path escapes the Explorer root"))?;
    walk_remote_path(
        service,
        session_id,
        canonical_root,
        &canonical_root.join(relative),
        follow_leaf,
        Some(canonical_root),
    )
    .await
}

pub(super) async fn walk_remote_path(
    service: &dyn labonair_explorer_host::RemoteExplorerService,
    session_id: &str,
    base: &Path,
    path: &Path,
    follow_leaf: bool,
    boundary: Option<&Path>,
) -> Result<PathBuf, CommandError> {
    let path = normalize_path(path)?;
    let relative = path
        .strip_prefix(base)
        .map_err(|_| CommandError::bad_args("remote path escapes its base"))?;
    let mut pending = path_components(relative);
    let mut current = base.to_path_buf();
    let mut symlink_hops = 0;

    while let Some(component) = pending.pop_front() {
        let entries = service
            .read_dir(
                session_id.to_string(),
                current.to_string_lossy().into_owned(),
            )
            .await
            .map_err(map_operation_error)?;
        let entry = entries
            .into_iter()
            .find(|entry| entry.name == component)
            .ok_or_else(|| CommandError::no_target("remote path does not exist"))?;
        let is_leaf = pending.is_empty();
        if entry.is_symlink && (!is_leaf || follow_leaf) {
            symlink_hops += 1;
            if symlink_hops > 40 {
                return Err(CommandError::bad_args(
                    "remote path contains a symlink loop",
                ));
            }
            let target = entry
                .symlink_target
                .as_deref()
                .ok_or_else(|| CommandError::failed("remote symlink target is unavailable"))?;
            let target = normalize_path(Path::new(target))?;
            if boundary.is_some_and(|boundary| !target.starts_with(boundary)) {
                return Err(CommandError::bad_args(
                    "remote symlink escapes the Explorer root",
                ));
            }
            let target_base = boundary.unwrap_or(Path::new("/"));
            let target_relative = target
                .strip_prefix(target_base)
                .map_err(|_| CommandError::bad_args("remote symlink escapes the Explorer root"))?;
            let mut expanded = path_components(target_relative);
            expanded.append(&mut pending);
            pending = expanded;
            current = target_base.to_path_buf();
            continue;
        }
        if !is_leaf && !entry.is_dir {
            return Err(CommandError::bad_args(
                "remote path parent is not a directory",
            ));
        }
        current.push(component);
        if boundary.is_some_and(|boundary| !current.starts_with(boundary)) {
            return Err(CommandError::bad_args(
                "remote path escapes the Explorer root",
            ));
        }
    }
    Ok(current)
}

pub(super) fn string_arg(args: &Value, name: &str) -> Option<String> {
    args.get(name).and_then(Value::as_str).map(str::to_string)
}

pub(super) fn optional_bool(args: &Value, name: &str) -> bool {
    args.get(name).and_then(Value::as_bool).unwrap_or(false)
}
