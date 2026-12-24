// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Confined `require` and script path resolution inside the config directory.

use super::*;

pub(super) fn resolve_script_path(path: &str) -> Result<PathBuf, mlua::Error> {
    if path.is_empty() || path.len() > 4096 {
        return Err(mlua::Error::runtime("script path must be 1 to 4096 bytes"));
    }
    let path = PathBuf::from(path);
    let path = if path.is_absolute() {
        path
    } else {
        std::env::current_dir()
            .map_err(mlua::Error::external)?
            .join(path)
    };
    if path.exists() {
        return path.canonicalize().map_err(mlua::Error::external);
    }
    let parent = path
        .parent()
        .ok_or_else(|| mlua::Error::runtime("script path has no parent directory"))?
        .canonicalize()
        .map_err(mlua::Error::external)?;
    let name = path
        .file_name()
        .ok_or_else(|| mlua::Error::runtime("script path has no file name"))?;
    Ok(parent.join(name))
}

pub(super) fn install_confined_require(lua: &Lua, config_dir: &Path) -> Result<(), ScriptError> {
    let root = config_dir.canonicalize().map_err(|error| {
        ScriptError::Evaluation(format!("could not resolve config directory: {error}"))
    })?;
    let cache = lua
        .create_table()
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    lua.globals()
        .set("__lab_require_cache", cache)
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    let require = lua
        .create_function(move |lua, module: String| {
            let cache: mlua::Table = lua.globals().get("__lab_require_cache")?;
            if let Some(value) = cache.get::<Option<Value>>(module.as_str())? {
                return Ok(value);
            }
            let path = resolve_module_path(&root, &module).map_err(|_| {
                mlua::Error::runtime(format!("module outside config directory: {module}"))
            })?;
            let source = std::fs::read_to_string(&path).map_err(mlua::Error::external)?;
            let value = lua
                .load(&source)
                .set_name(path.to_string_lossy())
                .eval::<Value>()?;
            cache.set(module, value.clone())?;
            Ok(value)
        })
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    lua.globals()
        .set("require", require)
        .map_err(|error| ScriptError::Evaluation(error.to_string()))
}

pub fn resolve_module_path(root: &Path, module: &str) -> Result<PathBuf, ScriptError> {
    let relative = PathBuf::from(module.replace('.', "/"));
    if relative.is_absolute()
        || relative.components().any(|part| {
            matches!(
                part,
                std::path::Component::ParentDir
                    | std::path::Component::RootDir
                    | std::path::Component::Prefix(_)
            )
        })
    {
        return Err(ScriptError::ModuleOutsideConfig(module.into()));
    }
    let mut candidates = vec![root.join("lua").join(&relative), root.join(&relative)];
    for candidate in &mut candidates {
        candidate.set_extension("luau");
        if let Ok(path) = candidate.canonicalize() {
            if path.starts_with(root) && path.is_file() {
                return Ok(path);
            }
        }
        candidate.set_extension("lua");
        if let Ok(path) = candidate.canonicalize() {
            if path.starts_with(root) && path.is_file() {
                return Ok(path);
            }
        }
    }
    Err(ScriptError::ModuleOutsideConfig(module.into()))
}
