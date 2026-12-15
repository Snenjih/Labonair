// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Theme-owned command registration and palette preview handling.

use gpui::{App, Entity, Task};
use labonair_commands::{
    decision_channel, CommandError, CommandRegistryError, CommandResult, Commands, Decision,
    PreviewHandlerRegistry, PreviewRequest,
};
use labonair_settings::{
    enqueue_user_settings_write, Settings as _, SettingsContent, SettingsStore, ThemeSettings,
};
use labonair_theme::command_provider::{
    change_app_theme_descriptor, change_color_mode_descriptor, change_editor_theme_descriptor,
    change_icon_theme_descriptor,
};
use labonair_theme::{EditorThemeId, ThemeMode, ThemeStore};
use serde_json::Value;

/// Register theme selection commands against the theme and settings owners.
pub fn register_commands(
    commands: &mut Commands,
    theme: &Entity<ThemeStore>,
    themes_dir: std::path::PathBuf,
) -> Result<(), CommandRegistryError> {
    let app_theme = theme.clone();
    commands.register(
        change_app_theme_descriptor(),
        std::rc::Rc::new(move |call, cx| {
            task_from_result((|| {
                let id = string_arg(&call, "id")?.to_string();
                if id != "default" && !app_theme.read(cx).registry().contains(&id) {
                    return Err(CommandError::no_target(format!("theme not found: {id}")));
                }
                let dark = app_theme.read(cx).mode() == ThemeMode::Dark;
                Ok(persist_user_setting(cx, move |settings| {
                    if dark {
                        settings.appearance.dark_theme = Some(id);
                    } else {
                        settings.appearance.light_theme = Some(id);
                    }
                }))
            })())
        }),
    )?;

    let icon_theme = theme.clone();
    commands.register(
        change_icon_theme_descriptor(),
        std::rc::Rc::new(move |call, cx| {
            task_from_result((|| {
                let id = string_arg(&call, "id")?.to_string();
                if !icon_theme.read(cx).icon_registry().contains(&id) {
                    return Err(CommandError::no_target(format!(
                        "icon theme not found: {id}"
                    )));
                }
                Ok(persist_user_setting(cx, move |settings| {
                    settings.appearance.icon_theme = Some(id);
                }))
            })())
        }),
    )?;

    commands.register(
        change_color_mode_descriptor(),
        std::rc::Rc::new(|call, cx| {
            use labonair_settings::content::general::ThemePref;

            task_from_result((|| {
                let mode = match string_arg(&call, "mode")? {
                    "system" => ThemePref::System,
                    "light" => ThemePref::Light,
                    "dark" => ThemePref::Dark,
                    _ => {
                        return Err(CommandError::bad_args(
                            "mode must be system, light, or dark",
                        ))
                    }
                };
                Ok(persist_user_setting(cx, move |settings| {
                    settings.general.theme = Some(mode)
                }))
            })())
        }),
    )?;

    commands.register(
        change_editor_theme_descriptor(),
        std::rc::Rc::new(|call, cx| {
            task_from_result((|| {
                let slug = string_arg(&call, "slug")?;
                let editor_theme = EditorThemeId::from_slug(slug).ok_or_else(|| {
                    CommandError::no_target(format!("editor theme not found: {slug}"))
                })?;
                let slug = editor_theme.slug().to_string();
                Ok(persist_user_setting(cx, move |settings| {
                    settings.editor.editor_theme = Some(slug);
                }))
            })())
        }),
    )?;

    let theme_for_install = theme.clone();
    let install_dir = themes_dir.clone();
    commands.register(
        labonair_theme::command_provider::install_descriptor(),
        std::rc::Rc::new(move |call, cx| {
            let id = match string_arg(&call, "id") {
                Ok(id) => id.to_string(),
                Err(error) => return Task::ready(Err(error)),
            };
            let mode = match mode_arg(&call) {
                Ok(mode) => mode,
                Err(error) => return Task::ready(Err(error)),
            };
            let family = theme_for_install
                .read(cx)
                .registry()
                .family_content(&id)
                .cloned();
            let Some(family) = family else {
                return Task::ready(Err(CommandError::no_target(format!(
                    "theme not found: {id}"
                ))));
            };
            create_theme(
                &theme_for_install,
                &install_dir,
                &format!("{} Copy", family.name),
                family,
                mode,
                cx,
            )
        }),
    )?;

    let theme_for_create = theme.clone();
    let create_dir = themes_dir.clone();
    commands.register(
        labonair_theme::command_provider::create_descriptor(),
        std::rc::Rc::new(move |call, cx| {
            let name = match string_arg(&call, "name") {
                Ok(name) if !name.trim().is_empty() => name.to_string(),
                Ok(_) => return Task::ready(Err(CommandError::bad_args("name cannot be empty"))),
                Err(error) => return Task::ready(Err(error)),
            };
            let base = match string_arg(&call, "base") {
                Ok(base) => base,
                Err(error) => return Task::ready(Err(error)),
            };
            let mode = match mode_arg(&call) {
                Ok(mode) => mode,
                Err(error) => return Task::ready(Err(error)),
            };
            let family = theme_for_create
                .read(cx)
                .registry()
                .family_content(base)
                .cloned();
            let Some(family) = family else {
                return Task::ready(Err(CommandError::no_target(format!(
                    "theme not found: {base}"
                ))));
            };
            create_theme(&theme_for_create, &create_dir, &name, family, mode, cx)
        }),
    )?;

    let theme_for_uninstall = theme.clone();
    let uninstall_dir = themes_dir.clone();
    commands.register(
        labonair_theme::command_provider::uninstall_descriptor(),
        std::rc::Rc::new(move |call, cx| {
            let id = match string_arg(&call, "id") {
                Ok(id) => id.to_string(),
                Err(error) => return Task::ready(Err(error)),
            };
            let family = theme_for_uninstall
                .read(cx)
                .registry()
                .family_content(&id)
                .cloned();
            let Some(_) = family else {
                return Task::ready(Err(CommandError::no_target(format!(
                    "theme not found: {id}"
                ))));
            };
            if labonair_theme::ThemeRegistry::is_builtin_id(&id) {
                return Task::ready(Err(CommandError::unavailable(
                    "built-in themes cannot be uninstalled",
                )));
            }
            if call.actor == labonair_commands::Actor::Automation && !call.force {
                return Task::ready(Err(CommandError::confirmation_required(
                    "uninstalling a theme removes its file; repeat with `force`",
                )));
            }
            if call.actor == labonair_commands::Actor::Automation {
                return uninstall_theme(&theme_for_uninstall, &uninstall_dir, &id, cx);
            }
            let Some(window) = call.window else {
                return Task::ready(Err(CommandError::unavailable("no window available")));
            };
            let Some(view) = crate::color_theme_view(window.window_id(), cx) else {
                return Task::ready(Err(CommandError::unavailable(
                    "the theme settings view is unavailable in this window",
                )));
            };
            let (sender, receiver) = decision_channel();
            view.update(cx, |view, cx| {
                view.request_uninstall(id.clone(), sender, cx)
            });
            let theme = theme_for_uninstall.clone();
            let dir = uninstall_dir.clone();
            cx.spawn(async move |cx| match receiver.await {
                Decision::Confirmed => {
                    let task = cx
                        .update(|cx| uninstall_theme(&theme, &dir, &id, cx))
                        .map_err(|_| {
                            CommandError::unavailable("the application is shutting down")
                        })?;
                    task.await
                }
                Decision::Cancelled => Err(CommandError::cancelled()),
            })
        }),
    )?;

    let reload_theme = theme.clone();
    commands.register(
        labonair_theme::command_provider::reload_descriptor(),
        std::rc::Rc::new(move |_, cx| {
            let task =
                crate::reload_user_themes_async(reload_theme.clone(), themes_dir.clone(), cx);
            cx.spawn(async move |_| {
                task.await
                    .map(|_| Value::Null)
                    .map_err(CommandError::failed)
            })
        }),
    )?;

    Ok(())
}

fn mode_arg(call: &labonair_commands::Call) -> Result<Option<bool>, CommandError> {
    match call.args.get("mode").and_then(Value::as_str) {
        None => Ok(None),
        Some("light") => Ok(Some(false)),
        Some("dark") => Ok(Some(true)),
        Some(_) => Err(CommandError::bad_args("mode must be light or dark")),
    }
}

fn create_theme(
    theme: &Entity<ThemeStore>,
    themes_dir: &std::path::Path,
    wanted: &str,
    family: labonair_theme::ThemeFamilyContent,
    mode: Option<bool>,
    cx: &mut App,
) -> Task<CommandResult> {
    let names = theme
        .read(cx)
        .list_themes()
        .into_iter()
        .map(|meta| meta.family)
        .collect::<Vec<_>>();
    let name = crate::custom_themes::free_name(&names, wanted);
    let themes_dir = themes_dir.to_path_buf();
    let write_dir = themes_dir.clone();
    let write = cx
        .background_executor()
        .spawn(async move { crate::custom_themes::create(&write_dir, &name, family) });
    let theme = theme.clone();
    cx.spawn(async move |cx| {
        let path = write.await.map_err(CommandError::failed)?;
        let Some(id) = path.file_stem().and_then(|stem| stem.to_str()) else {
            return Err(CommandError::failed("theme file has no id"));
        };
        let id = id.to_string();
        let reload = cx
            .update(|cx| crate::reload_user_themes_async(theme.clone(), themes_dir.clone(), cx))
            .map_err(|_| CommandError::unavailable("the application is shutting down"))?;
        reload.await.map_err(CommandError::failed)?;
        if let Some(dark) = mode {
            cx.update(|cx| crate::set_mode_theme(dark, &id, cx))
                .map_err(|_| CommandError::unavailable("the application is shutting down"))?;
        }
        Ok(serde_json::json!({"id": id}))
    })
}

fn uninstall_theme(
    theme: &Entity<ThemeStore>,
    themes_dir: &std::path::Path,
    id: &str,
    cx: &mut App,
) -> Task<CommandResult> {
    let selected_modes = [false, true]
        .into_iter()
        .filter(|dark| {
            ThemeSettings::try_get(cx).is_some_and(|settings| {
                if *dark {
                    settings.dark_theme() == id
                } else {
                    settings.light_theme() == id
                }
            })
        })
        .collect::<Vec<_>>();
    let themes_dir = themes_dir.to_path_buf();
    let id = id.to_string();
    let delete_dir = themes_dir.clone();
    let delete_id = id.clone();
    let delete = cx.background_executor().spawn(async move {
        crate::custom_themes::delete(&delete_dir.join(format!("{delete_id}.json")))
    });
    let theme = theme.clone();
    cx.spawn(async move |cx| {
        delete.await.map_err(CommandError::failed)?;
        let reload = cx
            .update(|cx| {
                for dark in selected_modes {
                    crate::set_mode_theme(dark, "default", cx);
                }
                crate::reload_user_themes_async(theme.clone(), themes_dir.clone(), cx)
            })
            .map_err(|_| CommandError::unavailable("the application is shutting down"))?;
        reload.await.map_err(CommandError::failed)?;
        Ok(Value::Null)
    })
}

fn string_arg<'a>(call: &'a labonair_commands::Call, name: &str) -> Result<&'a str, CommandError> {
    call.args
        .get(name)
        .and_then(Value::as_str)
        .ok_or_else(|| CommandError::bad_args(format!("{name} is required")))
}

fn task_from_result(result: Result<Task<CommandResult>, CommandError>) -> Task<CommandResult> {
    match result {
        Ok(task) => task,
        Err(error) => Task::ready(Err(error)),
    }
}

fn persist_user_setting(
    cx: &mut App,
    change: impl FnOnce(&mut SettingsContent) + 'static,
) -> Task<CommandResult> {
    if !cx.has_global::<SettingsStore>() {
        return Task::ready(Err(CommandError::unavailable(
            "settings store is unavailable",
        )));
    }
    let request = match cx
        .global_mut::<SettingsStore>()
        .update_user_settings_deferred(change)
    {
        Ok(Some(request)) => request,
        Ok(None) => return Task::ready(Ok(Value::Null)),
        Err(error) => return Task::ready(Err(CommandError::failed(error))),
    };
    let receiver = match enqueue_user_settings_write(request) {
        Ok(receiver) => receiver,
        Err(error) => return Task::ready(Err(CommandError::failed(error))),
    };
    let write = cx.background_executor().spawn(async move {
        receiver
            .recv()
            .unwrap_or_else(|_| Err("settings writer stopped before saving".to_string()))
    });
    cx.spawn(async move |_cx| {
        write
            .await
            .map(|()| Value::Null)
            .map_err(CommandError::failed)
    })
}

pub fn register_palette_preview_handlers(
    registry: &mut PreviewHandlerRegistry,
    theme: &Entity<ThemeStore>,
) {
    let app_theme = theme.clone();
    register_preview(registry, "app", move |request, cx| {
        if let Some(id) = request.args.first() {
            crate::preview_app_theme(Some(id), &app_theme, cx);
            let _ = app_theme.update(cx, |theme, cx| theme.preview_icon_theme(None, cx));
        }
    });
    let icon_theme = theme.clone();
    register_preview(registry, "icon", move |request, cx| {
        if let Some(id) = request.args.first() {
            crate::preview_app_theme(None, &icon_theme, cx);
            let _ = icon_theme.update(cx, |theme, cx| theme.preview_icon_theme(Some(id), cx));
        }
    });
    let reset_theme = theme.clone();
    register_preview(registry, "reset", move |_, cx| {
        crate::preview_app_theme(None, &reset_theme, cx);
        let _ = reset_theme.update(cx, |theme, cx| theme.preview_icon_theme(None, cx));
    });
}

fn register_preview(
    registry: &mut PreviewHandlerRegistry,
    kind: &'static str,
    handler: impl Fn(&PreviewRequest, &mut App) + 'static,
) {
    if let Err((owner, kind)) = registry.register("theme", kind, handler) {
        tracing::error!(owner, kind, "duplicate theme palette preview handler");
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    use gpui::{AppContext as _, TestAppContext};
    use labonair_commands::{Access, Actor, CommandErrorCode, CommandId, CommandTarget, Scope};
    use labonair_settings::{SettingsLayer, SettingsStore};
    use serde_json::json;

    use super::*;

    struct UnrestrictedHostAccess;

    impl labonair_commands::HostAccessSource for UnrestrictedHostAccess {
        fn snapshot(&self, _: &App) -> Task<Result<labonair_commands::HostAccess, String>> {
            Task::ready(Ok(labonair_commands::HostAccess::unrestricted()))
        }
    }

    fn install(cx: &mut TestAppContext) -> (Entity<ThemeStore>, std::path::PathBuf) {
        let themes_dir = std::env::temp_dir().join(format!(
            "labonair-theme-command-test-themes-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&themes_dir).expect("theme directory");
        let theme = cx.update(|cx| {
            let path = std::env::temp_dir().join(format!(
                "labonair-theme-command-test-{}.json",
                uuid::Uuid::new_v4()
            ));
            let mut store = SettingsStore::new(path);
            store.register_setting::<labonair_settings::GeneralSettings>();
            store.register_setting::<labonair_settings::TerminalSettings>();
            store.register_setting::<labonair_settings::EditorSettings>();
            store.register_setting::<labonair_settings::ThemeSettings>();
            store.set_layer(SettingsLayer::User, SettingsContent::default());
            cx.set_global(store);
            let theme = cx.new(|_| ThemeStore::new(gpui::WindowAppearance::Dark));
            crate::install_settings_bridge(&theme, cx);
            let mut commands = Commands::default();
            register_commands(&mut commands, &theme, themes_dir.clone())
                .expect("theme commands register");
            cx.set_global(commands);
            cx.set_global(labonair_commands::CommandServices {
                host_access: Some(Rc::new(UnrestrictedHostAccess)),
                ..Default::default()
            });
            theme
        });
        cx.run_until_parked();
        (theme, themes_dir)
    }

    fn run(cx: &mut TestAppContext, id: CommandId, args: Value) -> CommandResult {
        run_as(cx, Actor::User, id, args)
    }

    fn run_as(cx: &mut TestAppContext, actor: Actor, id: CommandId, args: Value) -> CommandResult {
        let answer = Rc::new(RefCell::new(None));
        let output = answer.clone();
        cx.update(|cx| {
            let task = labonair_commands::dispatch(cx, id, args, actor, CommandTarget::default());
            cx.spawn(async move |_| *output.borrow_mut() = Some(task.await))
                .detach();
        });
        let started = Instant::now();
        loop {
            cx.run_until_parked();
            if let Some(result) = answer.borrow_mut().take() {
                return result;
            }
            assert!(started.elapsed() < Duration::from_secs(30), "no answer");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[gpui::test]
    fn change_app_theme_with_an_unknown_id_is_no_target(cx: &mut TestAppContext) {
        let _ = install(cx);
        let error = run(
            cx,
            CommandId::new("view::ChangeAppTheme"),
            json!({"id": "missing-theme"}),
        )
        .expect_err("unknown theme must not be applied");
        assert_eq!(error.code, CommandErrorCode::NoTarget);
    }

    #[gpui::test]
    fn change_color_mode_with_an_invalid_mode_is_bad_args(cx: &mut TestAppContext) {
        let _ = install(cx);
        let error = run(
            cx,
            CommandId::new("view::ChangeColorMode"),
            json!({"mode": "sepia"}),
        )
        .expect_err("invalid mode must be rejected");
        assert_eq!(error.code, CommandErrorCode::BadArgs);
    }

    #[gpui::test]
    fn change_app_theme_applies_the_theme(cx: &mut TestAppContext) {
        let (theme, _) = install(cx);
        let themes_dir = std::env::temp_dir().join(format!(
            "labonair-theme-command-catalog-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&themes_dir).expect("theme directory");
        std::fs::write(
            themes_dir.join("command-theme.json"),
            r##"{"name":"Command Theme","themes":[{"name":"Command Dark","appearance":"dark","colors":{"primary":"#ff0000"}},{"name":"Command Light","appearance":"light","colors":{"primary":"#00ff00"}}]}"##,
        )
        .expect("theme file");
        theme.update(cx, |theme, cx| {
            theme.reload_user_themes(&themes_dir, cx);
        });
        cx.run_until_parked();

        assert_eq!(
            run(
                cx,
                CommandId::new("view::ChangeAppTheme"),
                json!({"id": "command-theme"}),
            )
            .expect("theme command succeeds"),
            Value::Null
        );
        cx.run_until_parked();
        let state = cx.update(|cx| {
            (
                theme.read(cx).active_theme_id(),
                labonair_theme::to_rgb8(theme.read(cx).primary()),
            )
        });
        assert_eq!(state, ("command-theme".to_string(), [0xff, 0x00, 0x00]));
        std::fs::remove_dir_all(themes_dir).expect("remove theme directory");
        let descriptor = cx.update(|cx| {
            let commands = cx.global::<Commands>();
            commands
                .descriptor(CommandId::new("view::ChangeAppTheme"))
                .expect("command descriptor registered")
                .clone()
        });
        assert_eq!(descriptor.access, Access::Change);
        assert_eq!(descriptor.scope, Scope::App);
    }

    #[gpui::test]
    fn theme_preview_and_reset_use_the_preview_registry(cx: &mut TestAppContext) {
        let (theme, themes_dir) = install(cx);
        std::fs::write(
            themes_dir.join("command-theme.json"),
            r##"{"name":"Command Theme","themes":[{"name":"Command Dark","appearance":"dark","colors":{"primary":"#ff0000"}},{"name":"Command Light","appearance":"light","colors":{"primary":"#00ff00"}}]}"##,
        )
        .expect("theme file");
        theme.update(cx, |theme, cx| {
            theme.reload_user_themes(&themes_dir, cx);
        });
        cx.run_until_parked();

        let mut registry = PreviewHandlerRegistry::default();
        register_palette_preview_handlers(&mut registry, &theme);
        let app_snapshot = labonair_theme::command_provider::app_themes_submenu([(
            "command-theme".into(),
            "Command Theme".into(),
            false,
        )]);
        let icon_snapshot = labonair_theme::command_provider::icon_themes_submenu([(
            labonair_theme::MATERIAL_ICON_THEME_ID.into(),
            "Material Icon Theme".into(),
            Some("built-in".into()),
            false,
        )]);
        let (original_primary, original_icon) = cx.update(|cx| {
            (
                labonair_theme::to_rgb8(theme.read(cx).primary()),
                theme
                    .read(cx)
                    .icon_theme()
                    .file_icon_path("main.rs")
                    .to_string(),
            )
        });
        let app_preview = app_snapshot.items[0]
            .preview
            .as_ref()
            .expect("app-theme row has a preview")
            .clone();
        let app_reset = app_snapshot
            .descriptor
            .preview_reset
            .as_ref()
            .expect("app-theme page has a reset")
            .clone();
        let icon_preview = icon_snapshot.items[0]
            .preview
            .as_ref()
            .expect("icon-theme row has a preview")
            .clone();
        let icon_reset = icon_snapshot
            .descriptor
            .preview_reset
            .as_ref()
            .expect("icon-theme page has a reset")
            .clone();

        cx.update(|cx| {
            assert!(registry.dispatch(&app_preview, cx));
            assert_ne!(
                labonair_theme::to_rgb8(theme.read(cx).primary()),
                original_primary
            );
            assert!(registry.dispatch(&app_reset, cx));
            assert_eq!(
                labonair_theme::to_rgb8(theme.read(cx).primary()),
                original_primary
            );

            assert!(registry.dispatch(&icon_preview, cx));
            assert_ne!(
                theme
                    .read(cx)
                    .icon_theme()
                    .file_icon_path("main.rs")
                    .to_string(),
                original_icon
            );
            assert!(registry.dispatch(&icon_reset, cx));
            assert_eq!(
                theme
                    .read(cx)
                    .icon_theme()
                    .file_icon_path("main.rs")
                    .to_string(),
                original_icon
            );
        });

        std::fs::remove_dir_all(themes_dir).expect("remove test themes");
    }

    #[gpui::test]
    fn theme_install_of_an_unknown_id_is_no_target(cx: &mut TestAppContext) {
        let _ = install(cx);
        let error = run(
            cx,
            labonair_theme::command_ids::INSTALL,
            json!({"id": "missing-theme"}),
        )
        .expect_err("unknown theme must not be installed");
        assert_eq!(error.code, CommandErrorCode::NoTarget);
    }

    #[gpui::test]
    fn theme_uninstall_without_force_requires_confirmation_for_automation(cx: &mut TestAppContext) {
        let (theme, themes_dir) = install(cx);
        let family = labonair_theme::ThemeFamilyContent::from_themes(
            "User Theme",
            &labonair_theme::Theme::light(),
            &labonair_theme::Theme::dark(),
        );
        std::fs::write(
            themes_dir.join("user-theme.json"),
            family.to_json().expect("serialize theme family"),
        )
        .expect("theme file");
        theme.update(cx, |theme, cx| {
            theme.reload_user_themes(&themes_dir, cx);
        });

        let error = run_as(
            cx,
            Actor::Automation,
            labonair_theme::command_ids::UNINSTALL,
            json!({"id": "user-theme"}),
        )
        .expect_err("automation must request confirmation");
        assert_eq!(error.code, CommandErrorCode::ConfirmationRequired);
        assert!(themes_dir.join("user-theme.json").exists());
    }

    #[gpui::test]
    fn theme_uninstall_waits_for_the_users_decision(cx: &mut TestAppContext) {
        let (theme, themes_dir) = install(cx);
        let family = labonair_theme::ThemeFamilyContent::from_themes(
            "User Theme",
            &labonair_theme::Theme::light(),
            &labonair_theme::Theme::dark(),
        );
        let path = themes_dir.join("user-theme.json");
        std::fs::write(&path, family.to_json().expect("serialize theme family"))
            .expect("theme file");
        theme.update(cx, |theme, cx| {
            theme.reload_user_themes(&themes_dir, cx);
        });
        cx.add_empty_window();
        let window = cx.update(|cx| cx.windows()[0]);
        cx.update(|cx| {
            cx.set_global(labonair_commands::CommandServices {
                main_window: Some(window),
                host_access: Some(Rc::new(UnrestrictedHostAccess)),
                ..Default::default()
            });
        });
        let view = window
            .update(cx, |_, window, cx| {
                let view = cx.new(|cx| {
                    crate::ColorThemeSettings::new(theme.clone(), themes_dir.clone(), |_, _| {}, cx)
                });
                crate::register_color_theme_view(window, &view, cx);
                view
            })
            .expect("theme Settings window");
        let result = Rc::new(RefCell::new(None));
        let output = result.clone();
        cx.update(|cx| {
            let task = labonair_commands::dispatch(
                cx,
                labonair_theme::command_ids::UNINSTALL,
                json!({"id": "user-theme"}),
                Actor::User,
                CommandTarget::default(),
            );
            cx.spawn(async move |_| *output.borrow_mut() = Some(task.await))
                .detach();
        });
        cx.run_until_parked();
        assert!(result.borrow().is_none());
        assert!(path.exists());

        view.update(cx, |view, cx| {
            view.answer_uninstall(Decision::Cancelled, cx)
        });
        let started = Instant::now();
        loop {
            cx.run_until_parked();
            if let Some(result) = result.borrow_mut().take() {
                assert_eq!(
                    result.as_ref().map(|_| ()).map_err(|error| error.code),
                    Err(CommandErrorCode::Cancelled)
                );
                break;
            }
            assert!(started.elapsed() < Duration::from_secs(30), "no answer");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(path.exists());
    }

    #[gpui::test]
    fn uninstall_button_dispatches_theme_uninstall(cx: &mut TestAppContext) {
        let observed = Rc::new(RefCell::new(None));
        let output = observed.clone();
        cx.update(|cx| {
            let mut commands = Commands::default();
            commands
                .register(
                    labonair_theme::command_provider::uninstall_descriptor(),
                    Rc::new(move |call, _| {
                        *output.borrow_mut() = Some(call.args.clone());
                        Task::ready(Ok(Value::Null))
                    }),
                )
                .expect("uninstall command registers");
            cx.set_global(commands);
            cx.set_global(labonair_commands::CommandServices::default());
            crate::settings_views::dispatch_uninstall(cx, "user-theme");
        });
        cx.run_until_parked();
        assert_eq!(
            observed.borrow_mut().take(),
            Some(json!({"id": "user-theme"}))
        );
    }
}
