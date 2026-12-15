// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Explorer commands.

use std::collections::VecDeque;
use std::future::Future;
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;

use gpui::{App, AppContext as _, Entity, Task};
use labonair_commands::{
    decision_channel, CommandError, CommandResult, Commands, Decision, Handler,
};
use labonair_commands_core::{
    Access, Actor, ArgKind, ArgSemantics, ArgSpec, CommandDescriptor, CommandId,
    CommandRegistryError, ResultSchema, Scope,
};
use labonair_explorer_host::{ExplorerRootTarget, RemoteExplorerTarget};
use serde_json::{json, Value};

use crate::{ClipOp, ExplorerView};

pub const OPEN: CommandId = CommandId::new("explorer::Open");
pub const PREVIEW: CommandId = CommandId::new("explorer::Preview");
pub const REVEAL: CommandId = CommandId::new("explorer::Reveal");
pub const NEW_FILE: CommandId = CommandId::new("explorer::NewFile");
pub const NEW_FOLDER: CommandId = CommandId::new("explorer::NewFolder");
pub const RENAME: CommandId = CommandId::new("explorer::Rename");
pub const DELETE: CommandId = CommandId::new("explorer::Delete");
pub const COPY: CommandId = CommandId::new("explorer::Copy");
pub const CUT: CommandId = CommandId::new("explorer::Cut");
pub const PASTE: CommandId = CommandId::new("explorer::Paste");
pub const COPY_PATH: CommandId = CommandId::new("explorer::CopyPath");
pub const OPEN_IN_TERMINAL: CommandId = CommandId::new("explorer::OpenInTerminal");
pub const REFRESH: CommandId = CommandId::new("explorer::Refresh");

fn host_arg() -> ArgSpec {
    ArgSpec {
        semantics: ArgSemantics::HostId,
        ..ArgSpec::optional(
            "host",
            ArgKind::String,
            "SSH host for a remote Explorer root",
        )
    }
}

fn explorer_descriptor(id: CommandId, title: &str, access: Access) -> CommandDescriptor {
    CommandDescriptor::new(id, title, "Explorer")
        .with_access(access)
        .with_scope(Scope::App)
        .with_result(ResultSchema::none())
        .with_arg(ArgSpec::optional(
            "root",
            ArgKind::String,
            "Absolute Explorer root; defaults to the active project root",
        ))
        .with_arg(host_arg())
}

pub fn command_descriptors() -> Vec<CommandDescriptor> {
    vec![
        explorer_descriptor(OPEN, "Explorer: Open", Access::Change)
            .with_arg(ArgSpec::optional(
                "path",
                ArgKind::String,
                "Path under the root",
            ))
            .with_arg(ArgSpec::optional(
                "preview",
                ArgKind::Boolean,
                "Open in the transient preview tab",
            )),
        explorer_descriptor(PREVIEW, "Explorer: Preview", Access::Change).with_arg(
            ArgSpec::required("path", ArgKind::String, "Path under the root"),
        ),
        explorer_descriptor(REVEAL, "Explorer: Reveal in Finder", Access::Change).with_arg(
            ArgSpec::optional("path", ArgKind::String, "Path under the root"),
        ),
        explorer_descriptor(NEW_FILE, "Explorer: New File", Access::Change)
            .with_arg(ArgSpec::optional(
                "dir",
                ArgKind::String,
                "Parent directory under the root",
            ))
            .with_arg(ArgSpec::optional("name", ArgKind::String, "New file name"))
            .with_result(ResultSchema::object([("path", ResultSchema::string())])),
        explorer_descriptor(NEW_FOLDER, "Explorer: New Folder", Access::Change)
            .with_arg(ArgSpec::optional(
                "dir",
                ArgKind::String,
                "Parent directory under the root",
            ))
            .with_arg(ArgSpec::optional(
                "name",
                ArgKind::String,
                "New folder name",
            ))
            .with_result(ResultSchema::object([("path", ResultSchema::string())])),
        explorer_descriptor(RENAME, "Explorer: Rename", Access::Change)
            .with_arg(ArgSpec::required(
                "path",
                ArgKind::String,
                "Path under the root",
            ))
            .with_arg(ArgSpec::optional("name", ArgKind::String, "New file name")),
        explorer_descriptor(DELETE, "Explorer: Delete", Access::Destructive)
            .confirms()
            .with_arg(ArgSpec::required(
                "paths",
                ArgKind::Array,
                "Paths under the root",
            )),
        explorer_descriptor(COPY, "Explorer: Copy", Access::Change).with_arg(ArgSpec::required(
            "paths",
            ArgKind::Array,
            "Paths under the root",
        )),
        explorer_descriptor(CUT, "Explorer: Cut", Access::Change).with_arg(ArgSpec::required(
            "paths",
            ArgKind::Array,
            "Paths under the root",
        )),
        explorer_descriptor(PASTE, "Explorer: Paste", Access::Change).with_arg(ArgSpec::required(
            "dir",
            ArgKind::String,
            "Destination under the root",
        )),
        explorer_descriptor(COPY_PATH, "Explorer: Copy Path", Access::Change)
            .with_arg(ArgSpec::required(
                "path",
                ArgKind::String,
                "Path under the root",
            ))
            .with_arg(ArgSpec::optional(
                "relative",
                ArgKind::Boolean,
                "Copy a path relative to the root",
            )),
        explorer_descriptor(
            OPEN_IN_TERMINAL,
            "Explorer: Open in Terminal",
            Access::Execute,
        )
        .with_arg(ArgSpec::required(
            "path",
            ArgKind::String,
            "Directory under the root",
        )),
        explorer_descriptor(REFRESH, "Explorer: Refresh", Access::Change),
    ]
}

pub fn register_commands(
    commands: &mut Commands,
    explorer: &Entity<ExplorerView>,
) -> Result<(), CommandRegistryError> {
    for descriptor in command_descriptors() {
        let id = descriptor.id;
        let view = explorer.clone();
        let handler: Handler = match id {
            OPEN => Rc::new(move |call, cx| open_handler(view.clone(), call, cx)),
            PREVIEW => Rc::new(move |call, cx| preview_handler(view.clone(), call, cx)),
            REVEAL => Rc::new(move |call, cx| reveal_handler(view.clone(), call, cx)),
            NEW_FILE => Rc::new(move |call, cx| create_handler(view.clone(), false, call, cx)),
            NEW_FOLDER => Rc::new(move |call, cx| create_handler(view.clone(), true, call, cx)),
            RENAME => Rc::new(move |call, cx| rename_handler(view.clone(), call, cx)),
            DELETE => Rc::new(move |call, cx| delete_handler(view.clone(), call, cx)),
            COPY => Rc::new(move |call, cx| clip_handler(view.clone(), ClipOp::Copy, call, cx)),
            CUT => Rc::new(move |call, cx| clip_handler(view.clone(), ClipOp::Cut, call, cx)),
            PASTE => Rc::new(move |call, cx| paste_handler(view.clone(), call, cx)),
            COPY_PATH => Rc::new(move |call, cx| copy_path_handler(view.clone(), call, cx)),
            OPEN_IN_TERMINAL => {
                Rc::new(move |call, cx| open_terminal_handler(view.clone(), call, cx))
            }
            REFRESH => Rc::new(move |call, cx| refresh_handler(view.clone(), call, cx)),
            _ => continue,
        };
        commands.register(descriptor, handler)?;
    }
    Ok(())
}

fn resolve_target(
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

fn normalize_path(path: &Path) -> Result<PathBuf, CommandError> {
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

fn path_arg(args: &Value, name: &str, root: &Path) -> Result<PathBuf, CommandError> {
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

fn path_list(args: &Value, root: &Path, name: &str) -> Result<Vec<PathBuf>, CommandError> {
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

fn descendant_path_arg(args: &Value, name: &str, root: &Path) -> Result<PathBuf, CommandError> {
    let path = path_arg(args, name, root)?;
    if path == root {
        return Err(CommandError::bad_args(format!(
            "`{name}` must be below the Explorer root"
        )));
    }
    Ok(path)
}

fn descendant_path_list(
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

fn path_components(path: &Path) -> VecDeque<String> {
    path.components()
        .filter_map(|component| match component {
            Component::Normal(value) => Some(value.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect()
}

pub(super) async fn resolve_remote_root(
    service: &dyn labonair_explorer_host::RemoteExplorerService,
    session_id: &str,
    root: &Path,
) -> Result<PathBuf, CommandError> {
    let root = normalize_path(root)?;
    walk_remote_path(service, session_id, Path::new("/"), &root, true, None).await
}

pub(super) async fn resolve_remote_path(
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

async fn walk_remote_path(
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

fn string_arg(args: &Value, name: &str) -> Option<String> {
    args.get(name).and_then(Value::as_str).map(str::to_string)
}

fn optional_bool(args: &Value, name: &str) -> bool {
    args.get(name).and_then(Value::as_bool).unwrap_or(false)
}

fn open_handler(
    view: Entity<ExplorerView>,
    call: labonair_commands::Call,
    cx: &mut App,
) -> Task<CommandResult> {
    let Some(path) = string_arg(&call.args, "path") else {
        if call.actor != Actor::User {
            return Task::ready(Err(CommandError::bad_args("`path` is required")));
        }
        let Some(window) = call.window else {
            return Task::ready(Err(CommandError::unavailable("no window available")));
        };
        let result = cx
            .update_window(window, move |_, window, cx| {
                view.update(cx, |view, cx| view.toggle_search(window, cx))
            })
            .map_err(|_| CommandError::unavailable("the window is gone"));
        return Task::ready(result.map(|()| Value::Null));
    };
    let planned = resolve_target(view.read(cx), &call.args, cx).and_then(|target| {
        let path = path_arg(&json!({"path": path}), "path", Path::new(&target.path))?;
        Ok((target, path, optional_bool(&call.args, "preview")))
    });
    let (target, path, preview) = match planned {
        Ok(planned) => planned,
        Err(error) => return Task::ready(Err(error)),
    };
    let Some(window) = call.window else {
        return Task::ready(Err(CommandError::unavailable("no window available")));
    };
    if let Some(remote) = target.remote.clone() {
        let service = view.read(cx).host.remote_service();
        let root = PathBuf::from(&target.path);
        return cx.spawn(async move |cx| {
            let canonical_root =
                resolve_remote_root(service.as_ref(), &remote.session_id, &root).await?;
            let path = resolve_remote_path(
                service.as_ref(),
                &remote.session_id,
                &canonical_root,
                &root,
                &path,
                true,
            )
            .await?;
            let path = path.to_string_lossy().into_owned();
            let result = cx
                .update(|cx| {
                    cx.update_window(window, move |_, window, cx| {
                        view.update(cx, |view, cx| {
                            if view
                                .host
                                .open_remote_file(remote.session_id, path, window, cx)
                            {
                                Ok(())
                            } else {
                                Err(CommandError::unavailable(
                                    "remote file opening is not available",
                                ))
                            }
                        })
                    })
                    .map_err(|_| CommandError::unavailable("the window is gone"))
                    .and_then(|result| result)
                })
                .map_err(|_| CommandError::unavailable("the application is shutting down"))?;
            result.map(|()| Value::Null)
        });
    }
    let root = PathBuf::from(&target.path);
    let executor = cx.background_executor().clone();
    cx.spawn(async move |cx| {
        let path = executor
            .spawn(async move { resolve_local_entry(&root, &path) })
            .await?;
        let result = cx
            .update(|cx| {
                cx.update_window(window, move |_, window, cx| {
                    view.update(cx, |view, cx| {
                        view.host.open_file(
                            path.to_string_lossy().into_owned(),
                            preview,
                            window,
                            cx,
                        );
                        cx.notify();
                        Ok::<(), CommandError>(())
                    })
                })
                .map_err(|_| CommandError::unavailable("the window is gone"))
                .and_then(|result| result)
            })
            .map_err(|_| CommandError::unavailable("the application is shutting down"))?;
        result.map(|()| Value::Null)
    })
}

fn preview_handler(
    view: Entity<ExplorerView>,
    call: labonair_commands::Call,
    cx: &mut App,
) -> Task<CommandResult> {
    let target = match resolve_target(view.read(cx), &call.args, cx) {
        Ok(target) => target,
        Err(error) => return Task::ready(Err(error)),
    };
    if target.remote.is_some() {
        return Task::ready(Err(CommandError::unavailable(
            "content preview is not available for a remote Explorer root",
        )));
    }
    let root = PathBuf::from(target.path);
    let path = match path_arg(&call.args, "path", &root) {
        Ok(path) => path,
        Err(error) => return Task::ready(Err(error)),
    };
    let Some(window) = call.window else {
        return Task::ready(Err(CommandError::unavailable("no window available")));
    };
    let executor = cx.background_executor().clone();
    cx.spawn(async move |cx| {
        let path = executor
            .spawn(async move { resolve_local_entry(&root, &path) })
            .await?;
        let path = path.to_string_lossy().into_owned();
        let result = cx
            .update(|cx| {
                cx.update_window(window, move |_, window, cx| {
                    view.update(cx, |view, cx| {
                        view.host.open_preview(path, window, cx);
                        cx.notify();
                        Ok::<(), CommandError>(())
                    })
                })
                .map_err(|_| CommandError::unavailable("the window is gone"))
                .and_then(|result| result)
            })
            .map_err(|_| CommandError::unavailable("the application is shutting down"))?;
        result.map(|()| Value::Null)
    })
}

fn reveal_handler(
    view: Entity<ExplorerView>,
    call: labonair_commands::Call,
    cx: &mut App,
) -> Task<CommandResult> {
    let planned = view.read(cx);
    let target = match resolve_target(planned, &call.args, cx) {
        Ok(target) => target,
        Err(error) => return Task::ready(Err(error)),
    };
    if target.remote.is_some() {
        return Task::ready(Err(CommandError::unavailable(
            "Finder reveal is not available for a remote Explorer root",
        )));
    }
    let root = PathBuf::from(&target.path);
    let path = match string_arg(&call.args, "path") {
        Some(_) => match path_arg(&call.args, "path", &root) {
            Ok(path) => path,
            Err(error) => return Task::ready(Err(error)),
        },
        None => match planned.host.active_file_path(cx).map(PathBuf::from) {
            Some(path) if path.starts_with(&root) => path,
            Some(_) => {
                return Task::ready(Err(CommandError::bad_args(
                    "the active file is outside the Explorer root",
                )))
            }
            None => return Task::ready(Err(CommandError::no_target("no file is active"))),
        },
    };
    let executor = cx.background_executor().clone();
    cx.spawn(async move |cx| {
        let path = executor
            .spawn(async move { resolve_local_entry(&root, &path) })
            .await?;
        cx.update(|cx| {
            cx.reveal_path(&path);
            Ok(Value::Null)
        })
        .map_err(|_| CommandError::unavailable("the application is shutting down"))?
    })
}

fn create_handler(
    view: Entity<ExplorerView>,
    is_dir: bool,
    call: labonair_commands::Call,
    cx: &mut App,
) -> Task<CommandResult> {
    let planned = view.read(cx);
    let target = match resolve_target(planned, &call.args, cx) {
        Ok(target) => target,
        Err(error) => return Task::ready(Err(error)),
    };
    let root = PathBuf::from(&target.path);
    let dir = match string_arg(&call.args, "dir") {
        Some(_) => match path_arg(&call.args, "dir", &root) {
            Ok(dir) => dir,
            Err(error) => return Task::ready(Err(error)),
        },
        None => root.clone(),
    };
    let Some(name) = string_arg(&call.args, "name") else {
        if call.actor != Actor::User {
            return Task::ready(Err(CommandError::bad_args("`name` is required")));
        }
        let Some(window) = call.window else {
            return Task::ready(Err(CommandError::unavailable("no window available")));
        };
        let result = cx
            .update_window(window, move |_, window, cx| {
                view.update(cx, |view, cx| view.begin_create(dir, is_dir, window, cx))
            })
            .map_err(|_| CommandError::unavailable("the window is gone"));
        return Task::ready(result.map(|()| Value::Null));
    };
    let name = name.trim().to_string();
    if !valid_name(&name) {
        return Task::ready(Err(CommandError::bad_args(
            "`name` must be a single path component",
        )));
    }
    let path = dir.join(name);
    if let Some(remote) = target.remote.clone() {
        let service = planned.host.remote_service();
        let root = PathBuf::from(&target.path);
        let directory = dir.clone();
        let name = path.file_name().unwrap_or_default().to_os_string();
        let action = Box::pin(async move {
            let canonical_root =
                resolve_remote_root(service.as_ref(), &remote.session_id, &root).await?;
            let canonical_dir = resolve_remote_path(
                service.as_ref(),
                &remote.session_id,
                &canonical_root,
                &root,
                &directory,
                true,
            )
            .await?;
            let result_path = canonical_dir.join(name).to_string_lossy().into_owned();
            service
                .create(remote.session_id, result_path.clone(), is_dir)
                .await
                .map_err(map_operation_error)?;
            Ok(json!({"path": result_path}))
        });
        return run_remote_operation(view, target, vec![dir], action, cx);
    }
    let path_text = path.to_string_lossy().into_owned();
    run_local_operation(
        view,
        target,
        vec![dir.clone()],
        move |root| {
            validate_local_directory(root, &dir)?;
            if is_dir {
                labonair_filesystem::mutate::create_dir_sync(&path_text)
                    .map_err(map_operation_error)?;
            } else {
                labonair_filesystem::mutate::create_file_sync(&path_text)
                    .map_err(map_operation_error)?;
            }
            Ok(json!({"path": path_text}))
        },
        cx,
    )
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && Path::new(name)
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
        && Path::new(name).components().count() == 1
}

fn rename_handler(
    view: Entity<ExplorerView>,
    call: labonair_commands::Call,
    cx: &mut App,
) -> Task<CommandResult> {
    let planned = resolve_target(view.read(cx), &call.args, cx).and_then(|target| {
        let path = descendant_path_arg(&call.args, "path", Path::new(&target.path))?;
        Ok((target, path))
    });
    let (target, path) = match planned {
        Ok(planned) => planned,
        Err(error) => return Task::ready(Err(error)),
    };
    let Some(name) = string_arg(&call.args, "name") else {
        if call.actor != Actor::User {
            return Task::ready(Err(CommandError::bad_args("`name` is required")));
        }
        let Some(window) = call.window else {
            return Task::ready(Err(CommandError::unavailable("no window available")));
        };
        let result = cx
            .update_window(window, move |_, window, cx| {
                view.update(cx, |view, cx| view.begin_rename(path, window, cx))
            })
            .map_err(|_| CommandError::unavailable("the window is gone"));
        return Task::ready(result.map(|()| Value::Null));
    };
    let name = name.trim().to_string();
    if !valid_name(&name) {
        return Task::ready(Err(CommandError::bad_args(
            "`name` must be a single path component",
        )));
    }
    let Some(parent) = path.parent().map(Path::to_path_buf) else {
        return Task::ready(Err(CommandError::bad_args(
            "`path` has no parent directory",
        )));
    };
    let destination = parent.join(&name);
    if destination == path {
        return Task::ready(Ok(Value::Null));
    }
    if let Some(remote) = target.remote.clone() {
        let service = view.read(cx).host.remote_service();
        let root = PathBuf::from(&target.path);
        let name = name.clone();
        let action = Box::pin(async move {
            let canonical_root =
                resolve_remote_root(service.as_ref(), &remote.session_id, &root).await?;
            let source = resolve_remote_path(
                service.as_ref(),
                &remote.session_id,
                &canonical_root,
                &root,
                &path,
                false,
            )
            .await?;
            let parent = source
                .parent()
                .ok_or_else(|| CommandError::bad_args("`path` has no parent directory"))?;
            let destination = parent.join(name);
            service
                .rename(
                    remote.session_id,
                    source.to_string_lossy().into_owned(),
                    destination.to_string_lossy().into_owned(),
                )
                .await
                .map_err(map_operation_error)
                .map(|()| Value::Null)
        });
        return run_remote_operation(view, target, vec![parent], action, cx);
    }
    let from = path.to_string_lossy().into_owned();
    let to = destination.to_string_lossy().into_owned();
    run_local_operation(
        view,
        target,
        vec![parent.clone()],
        move |root| {
            validate_local_entry(root, Path::new(&from))?;
            validate_local_directory(root, &parent)?;
            labonair_filesystem::mutate::rename_sync(&from, &to).map_err(map_operation_error)?;
            Ok(Value::Null)
        },
        cx,
    )
}

fn delete_handler(
    view: Entity<ExplorerView>,
    call: labonair_commands::Call,
    cx: &mut App,
) -> Task<CommandResult> {
    let target = match resolve_target(view.read(cx), &call.args, cx) {
        Ok(target) => target,
        Err(error) => return Task::ready(Err(error)),
    };
    let paths = match descendant_path_list(&call.args, Path::new(&target.path), "paths") {
        Ok(paths) => paths,
        Err(error) => return Task::ready(Err(error)),
    };
    if paths.is_empty() {
        return Task::ready(Err(CommandError::bad_args("`paths` must not be empty")));
    }
    if call.actor == Actor::Automation {
        if !call.force {
            return Task::ready(Err(CommandError::confirmation_required(
                "deleting Explorer paths requires confirmation; pass `force: true` to proceed",
            )));
        }
        return delete_paths(view, target, paths, cx);
    }

    let (reply, receiver) = decision_channel();
    view.update(cx, |view, cx| view.request_delete(paths.clone(), reply, cx));
    cx.spawn(async move |cx| {
        if receiver.await != Decision::Confirmed {
            return Err(CommandError::cancelled());
        }
        let task = cx
            .update(|cx| delete_paths(view, target, paths, cx))
            .map_err(|_| CommandError::unavailable("the application is shutting down"))?;
        task.await
    })
}

fn delete_paths(
    view: Entity<ExplorerView>,
    target: ExplorerRootTarget,
    paths: Vec<PathBuf>,
    cx: &mut App,
) -> Task<CommandResult> {
    let reload = paths
        .iter()
        .filter_map(|path| path.parent().map(Path::to_path_buf))
        .collect::<Vec<_>>();
    if let Some(remote) = target.remote.clone() {
        let service = view.read(cx).host.remote_service();
        let root = PathBuf::from(&target.path);
        let action = Box::pin(async move {
            let canonical_root =
                resolve_remote_root(service.as_ref(), &remote.session_id, &root).await?;
            for path in paths {
                let path = resolve_remote_path(
                    service.as_ref(),
                    &remote.session_id,
                    &canonical_root,
                    &root,
                    &path,
                    false,
                )
                .await?;
                service
                    .delete(
                        remote.session_id.clone(),
                        path.to_string_lossy().into_owned(),
                    )
                    .await
                    .map_err(map_operation_error)?;
            }
            Ok(Value::Null)
        });
        return run_remote_operation(view, target, reload, action, cx);
    }
    run_local_operation(
        view,
        target,
        reload,
        move |root| {
            for path in paths {
                validate_local_entry(root, &path)?;
                labonair_filesystem::mutate::delete_sync(&path.to_string_lossy())
                    .map_err(map_operation_error)?;
            }
            Ok(Value::Null)
        },
        cx,
    )
}

fn clip_handler(
    view: Entity<ExplorerView>,
    operation: ClipOp,
    call: labonair_commands::Call,
    cx: &mut App,
) -> Task<CommandResult> {
    let planned = view.update(cx, |explorer, cx| {
        let target = resolve_target(explorer, &call.args, cx)?;
        let paths = path_list(&call.args, Path::new(&target.path), "paths")?;
        if paths.is_empty() {
            return Err(CommandError::bad_args("`paths` must not be empty"));
        }
        explorer.clip_set(operation, paths, cx);
        Ok(Value::Null)
    });
    Task::ready(planned)
}

fn paste_handler(
    view: Entity<ExplorerView>,
    call: labonair_commands::Call,
    cx: &mut App,
) -> Task<CommandResult> {
    let planned = view.read(cx);
    let target = match resolve_target(planned, &call.args, cx) {
        Ok(target) => target,
        Err(error) => return Task::ready(Err(error)),
    };
    if target.remote.is_some() {
        return Task::ready(Err(CommandError::unavailable(
            "paste is not available for a remote Explorer root",
        )));
    }
    let dir = match path_arg(&call.args, "dir", Path::new(&target.path)) {
        Ok(dir) => dir,
        Err(error) => return Task::ready(Err(error)),
    };
    let Some(clip) = planned.clipboard.clone() else {
        return Task::ready(Err(CommandError::unavailable(
            "the Explorer clipboard is empty",
        )));
    };
    if clip.paths.iter().any(|path| {
        !path.starts_with(Path::new(&target.path))
            || path == &dir
            || dir.starts_with(path)
            || (clip.op == ClipOp::Cut && !crate::can_drop_into(path, &dir))
    }) {
        return Task::ready(Err(CommandError::bad_args("invalid paste destination")));
    }
    let reload = if clip.op == ClipOp::Cut {
        clip.paths
            .iter()
            .filter_map(|path| path.parent().map(Path::to_path_buf))
            .chain(std::iter::once(dir.clone()))
            .collect()
    } else {
        vec![dir.clone()]
    };
    let paths = clip
        .paths
        .iter()
        .map(|path| path.to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    let op = clip.op;
    let paths_count = clip.paths.len();
    let action_destination = dir.clone();
    let after = view.clone();
    let operation = run_local_operation(
        view,
        target,
        reload,
        move |root| {
            validate_local_directory(root, &dir)?;
            for path in &clip.paths {
                validate_local_entry(root, path)?;
            }
            match op {
                ClipOp::Copy => {
                    labonair_filesystem::mutate::copy_into_sync(&paths, &dir.to_string_lossy())
                        .map_err(map_operation_error)?;
                }
                ClipOp::Cut => {
                    for path in &paths {
                        labonair_filesystem::mutate::move_into_sync(path, &dir.to_string_lossy())
                            .map_err(map_operation_error)?;
                    }
                }
            }
            Ok(Value::Null)
        },
        cx,
    );
    cx.spawn(async move |cx| {
        let result = operation.await;
        if result.is_ok() {
            let _ = after.update(cx, |view, cx| {
                if op == ClipOp::Cut {
                    view.clipboard = None;
                }
                let (title, verb) = match op {
                    ClipOp::Copy => ("Files copied", "copied"),
                    ClipOp::Cut => ("Files moved", "moved"),
                };
                view.notify_file_operation_success(
                    title,
                    format!(
                        "{paths_count} item{} {verb}.",
                        if paths_count == 1 { "" } else { "s" }
                    ),
                    action_destination,
                    cx,
                );
            });
        }
        result
    })
}

fn copy_path_handler(
    view: Entity<ExplorerView>,
    call: labonair_commands::Call,
    cx: &mut App,
) -> Task<CommandResult> {
    let result = view.update(cx, |explorer, cx| {
        let target = resolve_target(explorer, &call.args, cx)?;
        let path = path_arg(&call.args, "path", Path::new(&target.path))?;
        let text = if optional_bool(&call.args, "relative") {
            path.strip_prefix(&target.path)
                .map_err(|_| CommandError::bad_args("`path` must stay under the root"))?
                .to_string_lossy()
                .into_owned()
        } else {
            path.to_string_lossy().into_owned()
        };
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        explorer.context_menu = None;
        cx.notify();
        Ok(Value::Null)
    });
    Task::ready(result)
}

fn open_terminal_handler(
    view: Entity<ExplorerView>,
    call: labonair_commands::Call,
    cx: &mut App,
) -> Task<CommandResult> {
    let target = match resolve_target(view.read(cx), &call.args, cx) {
        Ok(target) => target,
        Err(error) => return Task::ready(Err(error)),
    };
    let path = match path_arg(&call.args, "path", Path::new(&target.path)) {
        Ok(path) => path,
        Err(error) => return Task::ready(Err(error)),
    };
    let Some(window) = call.window else {
        return Task::ready(Err(CommandError::unavailable("no window available")));
    };
    if let Some(remote) = target.remote.clone() {
        let service = view.read(cx).host.remote_service();
        let root = PathBuf::from(&target.path);
        return cx.spawn(async move |cx| {
            let canonical_root =
                resolve_remote_root(service.as_ref(), &remote.session_id, &root).await?;
            let path = resolve_remote_path(
                service.as_ref(),
                &remote.session_id,
                &canonical_root,
                &root,
                &path,
                true,
            )
            .await?;
            let path = path.to_string_lossy().into_owned();
            let result = cx
                .update(|cx| {
                    cx.update_window(window, move |_, window, cx| {
                        view.update(cx, |view, cx| {
                            if view
                                .host
                                .open_remote_terminal(remote.session_id, path, window, cx)
                            {
                                Ok(())
                            } else {
                                Err(CommandError::unavailable(
                                    "remote terminal opening is not available",
                                ))
                            }
                        })
                    })
                    .map_err(|_| CommandError::unavailable("the window is gone"))
                    .and_then(|result| result)
                })
                .map_err(|_| CommandError::unavailable("the application is shutting down"))?;
            result.map(|()| Value::Null)
        });
    }
    let root = PathBuf::from(&target.path);
    let executor = cx.background_executor().clone();
    cx.spawn(async move |cx| {
        let path = executor
            .spawn(async move {
                validate_local_directory(&root, &path)?;
                std::fs::canonicalize(&path).map_err(map_io_error)
            })
            .await?;
        let result = cx
            .update(|cx| {
                cx.update_window(window, move |_, window, cx| {
                    view.update(cx, |view, cx| {
                        view.host
                            .open_terminal_in(path.to_string_lossy().into_owned(), window, cx);
                        cx.notify();
                        Ok::<(), CommandError>(())
                    })
                })
                .map_err(|_| CommandError::unavailable("the window is gone"))
                .and_then(|result| result)
            })
            .map_err(|_| CommandError::unavailable("the application is shutting down"))?;
        result.map(|()| Value::Null)
    })
}

fn refresh_handler(
    view: Entity<ExplorerView>,
    call: labonair_commands::Call,
    cx: &mut App,
) -> Task<CommandResult> {
    let result = view.update(cx, |view, cx| {
        let target = resolve_target(view, &call.args, cx)?;
        let target_is_current = view.model.root.as_deref() == Some(Path::new(&target.path))
            && view.model.remote_target == target.remote;
        view.set_root(Some(target.clone()), cx);
        if target_is_current {
            view.load_dir(PathBuf::from(&target.path), true, cx);
        }
        Ok(Value::Null)
    });
    Task::ready(result)
}

fn run_local_operation(
    view: Entity<ExplorerView>,
    target: ExplorerRootTarget,
    reload: Vec<PathBuf>,
    operation: impl FnOnce(&Path) -> Result<Value, CommandError> + Send + 'static,
    cx: &mut App,
) -> Task<CommandResult> {
    let root = PathBuf::from(&target.path);
    cx.spawn(async move |cx| {
        let result = cx
            .background_executor()
            .spawn(async move { operation(&root) })
            .await;
        let _ = view.update(cx, |view, cx| {
            if view.model.root.as_deref() == Some(Path::new(&target.path))
                && view.model.remote_target == target.remote
            {
                for directory in reload {
                    view.load_dir(directory, true, cx);
                }
            }
        });
        result
    })
}

fn run_remote_operation(
    view: Entity<ExplorerView>,
    target: ExplorerRootTarget,
    reload: Vec<PathBuf>,
    operation: impl Future<Output = CommandResult> + Send + 'static,
    cx: &mut App,
) -> Task<CommandResult> {
    let tokio = view.read(cx).tokio.clone();
    let operation = tokio.spawn(operation);
    cx.spawn(async move |cx| {
        let result = operation
            .await
            .unwrap_or_else(|error| Err(CommandError::failed(error.to_string())));
        let _ = view.update(cx, |view, cx| {
            if view.model.root.as_deref() == Some(Path::new(&target.path))
                && view.model.remote_target == target.remote
            {
                for directory in reload {
                    view.load_dir(directory, true, cx);
                }
            }
        });
        result
    })
}

fn validate_local_directory(root: &Path, directory: &Path) -> Result<(), CommandError> {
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

fn validate_local_entry(root: &Path, entry: &Path) -> Result<(), CommandError> {
    resolve_local_entry(root, entry).map(|_| ())
}

fn resolve_local_entry(root: &Path, entry: &Path) -> Result<PathBuf, CommandError> {
    let canonical_root = std::fs::canonicalize(root).map_err(map_io_error)?;
    let canonical_entry = std::fs::canonicalize(entry).map_err(map_io_error)?;
    if !canonical_entry.starts_with(&canonical_root) {
        return Err(CommandError::bad_args("path escapes the Explorer root"));
    }
    Ok(canonical_entry)
}

fn map_operation_error(message: String) -> CommandError {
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

fn map_io_error(error: std::io::Error) -> CommandError {
    match error.kind() {
        std::io::ErrorKind::NotFound => CommandError::no_target(error.to_string()),
        std::io::ErrorKind::PermissionDenied => CommandError::denied(error.to_string()),
        std::io::ErrorKind::AlreadyExists => CommandError::failed(error.to_string()),
        _ => CommandError::failed(error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use gpui::{AppContext as _, TestAppContext};
    use labonair_commands::test_support::FakeHostAccess;
    use labonair_commands::{dispatch, CommandServices};
    use labonair_commands_core::{
        Actor, CommandErrorCode, CommandResult, CommandTarget, HostAccess,
    };
    use serde_json::{json, Value};

    use super::*;

    struct Root(PathBuf);

    impl Root {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "labonair-explorer-command-{}",
                uuid::Uuid::new_v4()
            ));
            std::fs::create_dir_all(&path).expect("create fixture root");
            Self(path)
        }
    }

    impl Drop for Root {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).ok();
        }
    }

    fn setup(
        cx: &mut TestAppContext,
        root: &Path,
    ) -> (Entity<ExplorerView>, tokio::runtime::Runtime) {
        let runtime = tokio::runtime::Runtime::new().expect("test Tokio runtime");
        let view = cx.update(|cx| {
            labonair_notifications::init(cx);
            let theme = cx.new(|_| labonair_theme::ThemeStore::new(gpui::WindowAppearance::Dark));
            let host = labonair_explorer_host::ExplorerHost::new(
                |_, _, _, _| {},
                |_, _, _| {},
                |_, _, _| {},
                |_| None,
            );
            let view = cx.new(|cx| ExplorerView::new(theme, host, runtime.handle().clone(), cx));
            view.update(cx, |view, cx| {
                view.set_root(
                    Some(ExplorerRootTarget::local(
                        root.to_string_lossy().into_owned(),
                    )),
                    cx,
                )
            });
            let mut commands = Commands::default();
            register_commands(&mut commands, &view).expect("Explorer command registration");
            cx.set_global(commands);
            cx.set_global(CommandServices {
                host_access: Some(FakeHostAccess::new(Ok(HostAccess::unrestricted()))),
                ..Default::default()
            });
            view
        });
        (view, runtime)
    }

    fn start(
        cx: &mut TestAppContext,
        id: CommandId,
        args: Value,
        actor: Actor,
    ) -> Arc<Mutex<Option<CommandResult>>> {
        let result = Arc::new(Mutex::new(None));
        let output = result.clone();
        cx.update(|cx| {
            let task = dispatch(cx, id, args, actor, CommandTarget::default());
            cx.spawn(async move |_| {
                *output.lock().expect("command result") = Some(task.await);
            })
            .detach();
        });
        cx.run_until_parked();
        result
    }

    fn finish(
        cx: &mut TestAppContext,
        result: &Arc<Mutex<Option<CommandResult>>>,
    ) -> CommandResult {
        let started = Instant::now();
        loop {
            cx.run_until_parked();
            if let Some(result) = result.lock().expect("command result").take() {
                return result;
            }
            assert!(
                started.elapsed() < Duration::from_secs(30),
                "command did not finish"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn run(cx: &mut TestAppContext, id: CommandId, args: Value, actor: Actor) -> CommandResult {
        let result = start(cx, id, args, actor);
        finish(cx, &result)
    }

    #[gpui::test]
    fn explorer_delete_with_an_empty_list_is_bad_args(cx: &mut TestAppContext) {
        let root = Root::new();
        let (_view, _runtime) = setup(cx, &root.0);
        let error = run(
            cx,
            DELETE,
            json!({"root": root.0.to_string_lossy(), "paths": []}),
            Actor::User,
        )
        .expect_err("empty delete list");
        assert_eq!(error.code, CommandErrorCode::BadArgs);
    }

    #[gpui::test]
    fn explorer_delete_without_force_requires_confirmation_for_automation(cx: &mut TestAppContext) {
        let root = Root::new();
        let path = root.0.join("item.txt");
        std::fs::write(&path, "data").expect("fixture file");
        let (_view, _runtime) = setup(cx, &root.0);
        let error = run(
            cx,
            DELETE,
            json!({"root": root.0.to_string_lossy(), "paths": [path.to_string_lossy()]}),
            Actor::Automation,
        )
        .expect_err("automation must confirm delete");
        assert_eq!(error.code, CommandErrorCode::ConfirmationRequired);
    }

    #[gpui::test]
    fn explorer_delete_waits_for_the_users_decision(cx: &mut TestAppContext) {
        let root = Root::new();
        let path = root.0.join("item.txt");
        std::fs::write(&path, "data").expect("fixture file");
        let (view, _runtime) = setup(cx, &root.0);
        let result = start(
            cx,
            DELETE,
            json!({"root": root.0.to_string_lossy(), "paths": [path.to_string_lossy()]}),
            Actor::User,
        );
        cx.read(|cx| assert!(view.read(cx).confirm_delete.is_open()));
        assert!(path.exists(), "delete is deferred until confirmation");
        cx.update(|cx| view.update(cx, |view, cx| view.confirm_delete_now(cx)));
        assert!(finish(cx, &result).is_ok());
        assert!(!path.exists());
    }

    #[gpui::test]
    fn explorer_delete_is_cancelled_when_the_root_changes(cx: &mut TestAppContext) {
        let root = Root::new();
        let next_root = Root::new();
        let path = root.0.join("item.txt");
        std::fs::write(&path, "data").expect("fixture file");
        let (view, _runtime) = setup(cx, &root.0);
        let result = start(
            cx,
            DELETE,
            json!({"root": root.0.to_string_lossy(), "paths": [path.to_string_lossy()]}),
            Actor::User,
        );
        cx.update(|cx| {
            view.update(cx, |view, cx| {
                view.set_root(
                    Some(ExplorerRootTarget::local(
                        next_root.0.to_string_lossy().into_owned(),
                    )),
                    cx,
                );
            });
        });
        let error = finish(cx, &result).expect_err("root change cancels pending delete");
        assert_eq!(error.code, CommandErrorCode::Cancelled);
        assert!(path.exists());
    }

    #[gpui::test]
    fn explorer_delete_rejects_the_root_path(cx: &mut TestAppContext) {
        let root = Root::new();
        let (_view, _runtime) = setup(cx, &root.0);
        let error = run(
            cx,
            DELETE,
            json!({
                "root": root.0.to_string_lossy(),
                "paths": [root.0.to_string_lossy()]
            }),
            Actor::Automation,
        )
        .expect_err("root cannot be deleted from the Explorer");
        assert_eq!(error.code, CommandErrorCode::BadArgs);
    }

    #[gpui::test]
    fn explorer_rename_onto_an_existing_name_is_failed(cx: &mut TestAppContext) {
        let root = Root::new();
        let source = root.0.join("source.txt");
        let destination = root.0.join("destination.txt");
        std::fs::write(&source, "source").expect("source fixture");
        std::fs::write(&destination, "destination").expect("destination fixture");
        let (_view, _runtime) = setup(cx, &root.0);
        let error = run(
            cx,
            RENAME,
            json!({
                "root": root.0.to_string_lossy(),
                "path": source.to_string_lossy(),
                "name": "destination.txt"
            }),
            Actor::User,
        )
        .expect_err("rename must not overwrite");
        assert_eq!(error.code, CommandErrorCode::Failed);
        assert!(source.exists());
        assert!(destination.exists());
    }

    #[gpui::test]
    fn explorer_new_file_returns_the_path(cx: &mut TestAppContext) {
        let root = Root::new();
        let (view, _runtime) = setup(cx, &root.0);
        let result = run(
            cx,
            NEW_FILE,
            json!({
                "root": root.0.to_string_lossy(),
                "dir": root.0.to_string_lossy(),
                "name": "created.txt"
            }),
            Actor::User,
        )
        .expect("new file");
        assert_eq!(
            result,
            json!({"path": root.0.join("created.txt").to_string_lossy()})
        );
        assert!(root.0.join("created.txt").is_file());
        cx.read(|cx| assert!(view.read(cx).model.root.as_deref() == Some(root.0.as_path())));
    }

    #[gpui::test]
    fn context_menu_delete_dispatches_explorer_delete(cx: &mut TestAppContext) {
        let root = Root::new();
        let path = root.0.join("item.txt");
        std::fs::write(&path, "data").expect("fixture file");
        let (view, _runtime) = setup(cx, &root.0);
        cx.update(|cx| view.update(cx, |view, cx| view.dispatch_delete(vec![path.clone()], cx)));
        cx.run_until_parked();
        cx.read(|cx| assert!(view.read(cx).confirm_delete.is_open()));
        assert!(path.exists());
    }

    #[gpui::test]
    fn explorer_path_outside_the_roots_is_bad_args(cx: &mut TestAppContext) {
        let root = Root::new();
        let (_view, _runtime) = setup(cx, &root.0);
        let outside = root.0.join("..").join("outside.txt");
        let error = run(
            cx,
            OPEN,
            json!({
                "root": root.0.to_string_lossy(),
                "path": outside.to_string_lossy()
            }),
            Actor::User,
        )
        .expect_err("path outside root");
        assert_eq!(error.code, CommandErrorCode::BadArgs);
    }
}
