//! The single read and write path for the shared user `config.json`.
//!
//! Every writer edits the existing text, so comments and keys owned by others
//! survive. A file that cannot be read or parsed is never overwritten.

use serde_json::{Map, Value};
use std::io;
use std::path::Path;
use std::sync::{Mutex, PoisonError};

/// File name of the shared user config inside the config directory.
pub const CONFIG_FILE: &str = "config.json";

static WRITE_LOCK: Mutex<()> = Mutex::new(());

fn parse(path: &Path, text: &str) -> Result<Map<String, Value>, String> {
    let value = jsonc_parser::parse_to_serde_value(text, &Default::default())
        .map_err(|error| format!("{}: invalid JSONC: {error}", path.display()))?;
    match value {
        None => Ok(Map::new()),
        Some(Value::Object(map)) => Ok(map),
        Some(_) => Err(format!("{}: root must be an object", path.display())),
    }
}

fn read_text(path: &Path) -> Result<String, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(format!("could not read {}: {error}", path.display())),
    }
}

/// The parsed config object. A missing file is an empty object.
pub fn read(path: &Path) -> Result<Map<String, Value>, String> {
    parse(path, &read_text(path)?)
}

/// Edit the config text under the write lock and replace the file atomically.
/// `edit` receives text that parses as an object.
pub fn edit_text(
    path: &Path,
    edit: impl FnOnce(&mut String) -> Result<(), String>,
) -> Result<(), String> {
    let _guard = WRITE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let mut text = read_text(path)?;
    parse(path, &text)?;
    if text.trim().is_empty() {
        text = "{}\n".to_string();
    }
    edit(&mut text)?;
    parse(path, &text)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    }
    labonair_util::fs::atomic_write(path, text.as_bytes(), None)
        .map_err(|error| format!("could not write {}: {error}", path.display()))
}

/// Change top-level keys, rewriting only what differs.
pub fn update(path: &Path, change: impl FnOnce(&mut Map<String, Value>)) -> Result<(), String> {
    edit_text(path, |text| {
        let old = parse(path, text)?;
        let mut new = old.clone();
        change(&mut new);
        let indent = crate::infer_json_indent_size(text);
        crate::update_value_in_json_text(
            text,
            &mut Vec::new(),
            indent,
            &Value::Object(old),
            &Value::Object(new),
            &mut Vec::new(),
        );
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn scratch(tag: &str, content: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir()
            .join(format!("labonair-config-{tag}-{}", std::process::id()))
            .join(CONFIG_FILE);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, content).unwrap();
        path
    }

    #[test]
    fn update_keeps_comments_and_foreign_keys() {
        let path = scratch("keep", "{\n  // mine\n  \"theme\": \"dark\", // t\n}\n");
        update(&path, |map| {
            map.insert("hidden".into(), json!({ "a": true }));
        })
        .unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("// mine") && text.contains("// t"), "{text}");
        let map = read(&path).unwrap();
        assert_eq!(map["theme"], "dark");
        assert_eq!(map["hidden"]["a"], true);

        update(&path, |map| {
            map.remove("hidden");
        })
        .unwrap();
        let map = read(&path).unwrap();
        assert!(!map.contains_key("hidden"));
        assert_eq!(map["theme"], "dark");
    }

    #[test]
    fn unparseable_file_is_left_alone() {
        for broken in ["{ \"theme\": ", "[1]"] {
            let path = scratch("broken", broken);
            assert!(update(&path, |map| map.clear()).is_err());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), broken);
        }
    }
}
