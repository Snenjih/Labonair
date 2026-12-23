//! `config::Check` and `config::Reload`: reading and reloading the user's settings layer.

use std::rc::Rc;

use gpui::{App, Task};
use labonair_commands::{Commands, Handler};
use labonair_commands_core::{
    Access, CommandDescriptor, CommandError, CommandId, CommandRegistryError, ResultSchema, Scope,
};
use serde_json::{json, Value};

const CONFIG_CHECK: CommandId = CommandId::new("config::Check");
const CONFIG_RELOAD: CommandId = CommandId::new("config::Reload");

pub type ReloadUserLayer = Rc<dyn Fn(&mut App) -> Task<Result<(), String>>>;
pub type ReloadKeymap = Rc<dyn Fn(&mut App) -> Task<Result<(), String>>>;

pub fn register_commands(
    commands: &mut Commands,
    reload_keymap: ReloadKeymap,
) -> Result<(), CommandRegistryError> {
    register_commands_with_reload(
        commands,
        Rc::new(|cx| labonair_settings::reload_user_layer(cx)),
        reload_keymap,
    )
}

pub fn register_commands_with_reload(
    commands: &mut Commands,
    reload_user_layer: ReloadUserLayer,
    reload_keymap: ReloadKeymap,
) -> Result<(), CommandRegistryError> {
    let check: Handler = Rc::new(|_, cx| Task::ready(Ok(config_report(cx))));
    commands.register(config_check_descriptor(), check)?;

    let reload_user_layer = reload_user_layer.clone();
    let reload_keymap = reload_keymap.clone();
    let reload: Handler = Rc::new(move |_, cx| {
        let reload = reload_user_layer(cx);
        let reload_keymap = reload_keymap.clone();
        cx.spawn(async move |cx| {
            reload.await.map_err(CommandError::failed)?;
            let keymap_reload = cx
                .update(|cx| reload_keymap(cx))
                .map_err(|error| CommandError::failed(error.to_string()))?;
            keymap_reload.await.map_err(CommandError::failed)?;
            Ok(json!({"settings": "reloaded", "keymap": "reloaded"}))
        })
    });
    commands.register(config_reload_descriptor(), reload)
}

pub fn config_check_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(CONFIG_CHECK, "Check Settings", "Automation")
        .without_palette_row()
        .with_access(Access::Read)
        .with_scope(Scope::App)
        .with_result(ResultSchema::object([
            ("valid", ResultSchema::boolean()),
            ("errors", ResultSchema::array(ResultSchema::any())),
            ("warnings", ResultSchema::array(ResultSchema::any())),
        ]))
}

pub fn config_reload_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(CONFIG_RELOAD, "Reload Settings", "Automation")
        .without_palette_row()
        .with_access(Access::Change)
        .with_scope(Scope::App)
        .with_result(ResultSchema::object([
            ("settings", ResultSchema::string()),
            ("keymap", ResultSchema::string()),
        ]))
}

fn config_report(cx: &App) -> Value {
    let store = cx.global::<labonair_settings::SettingsStore>();
    let mut errors = Vec::new();
    if let Some(error) = store.user_json_error() {
        errors.push(json!({"kind": "json", "message": error}));
    }
    errors.extend(
        store
            .parse_errors()
            .iter()
            .map(|error| json!({"kind": "area", "area": error.area, "message": error.message})),
    );
    errors.extend(store.schema_errors().iter().map(|error| {
        json!({
            "kind": "schema",
            "path": error.json_path,
            "message": error.message,
            "line": error.line,
            "column": error.col
        })
    }));
    let warnings = store
        .schema_warnings()
        .iter()
        .map(|warning| {
            json!({
                "path": warning.json_path,
                "message": warning.message,
                "line": warning.line,
                "column": warning.col
            })
        })
        .collect::<Vec<_>>();
    json!({
        "valid": errors.is_empty(),
        "errors": errors,
        "warnings": warnings
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;
    use labonair_commands::{CommandServices, Commands};
    use labonair_commands_core::{Actor, CommandTarget};

    #[gpui::test]
    fn config_check_reports_invalid_settings(cx: &mut TestAppContext) {
        let directory =
            std::env::temp_dir().join(format!("labonair-config-check-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).expect("create config directory");
        let path = directory.join("settings.json");
        std::fs::write(&path, r#"{"general":{"controlSocket":"invalid"}}"#)
            .expect("write invalid settings");

        let mut store = labonair_settings::SettingsStore::new(path.clone());
        store.reload_user_layer();
        cx.update(|cx| {
            cx.set_global(store);
            let mut commands = Commands::default();
            register_commands_with_reload(
                &mut commands,
                Rc::new(|cx| cx.spawn(async move |_| Ok(()))),
                Rc::new(|cx| cx.spawn(async move |_| Ok(()))),
            )
            .expect("register config commands");
            cx.set_global(commands);
            cx.set_global(CommandServices::default());
        });

        let (sender, receiver) = std::sync::mpsc::channel();
        cx.update(|cx| {
            let task = labonair_commands::dispatch(
                cx,
                CONFIG_CHECK,
                Value::Null,
                Actor::User,
                CommandTarget::default(),
            );
            cx.spawn(async move |_| {
                let _ = sender.send(task.await);
            })
            .detach();
        });
        cx.run_until_parked();
        let report = receiver
            .try_recv()
            .expect("config check answered")
            .expect("config check succeeded");
        assert_eq!(report["valid"], false);
        assert!(!report["errors"].as_array().expect("errors").is_empty());
        assert!(report["warnings"].is_array());
        std::fs::remove_dir_all(directory).expect("remove config directory");
    }
}
