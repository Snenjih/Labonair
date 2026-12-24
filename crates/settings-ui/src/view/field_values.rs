// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Reading, writing and resetting setting values.

use super::*;

impl SettingsView {
    /// The effective value of the field at `path`, for visibility rules.
    pub(super) fn path_value(&self, path: &str, cx: &App) -> Option<Value> {
        self.field_by_path(path)
            .and_then(|field| self.field_value(field, cx))
    }

    /// Recompute which rows do not apply. Called before every use, so a write
    /// from any source shows or hides rows on the next frame.
    pub(crate) fn refresh_hidden(&mut self, cx: &App) {
        let value = |path: &str| self.path_value(path, cx);
        self.hidden = crate::visibility::RULES
            .iter()
            .flat_map(|(rows, _, _)| rows.iter().copied())
            .filter(|row| crate::visibility::hidden_by(row, &value).is_some())
            .collect();
    }

    pub(crate) fn field_by_path(&self, json_path: &str) -> Option<&AnyField> {
        self.all_fields.iter().find(|f| f.json_path == json_path)
    }

    /// The field's effective (merged) value, `None` if the layered store
    /// isn't published yet (headless/tests without `labonair_settings::init`).
    pub(crate) fn field_value(&self, field: &AnyField, cx: &App) -> Option<Value> {
        let store = cx.try_global::<SettingsStore>()?;
        (field.get)(store.merged())
    }

    /// Which layer supplies `field`'s effective value (rule 5).
    pub(crate) fn field_source(&self, field: &AnyField, cx: &App) -> SettingSource {
        match cx.try_global::<SettingsStore>() {
            None => SettingSource::Default,
            Some(store) => match store.source_of(field.json_path) {
                labonair_settings::SettingsLayer::Default => SettingSource::Default,
                labonair_settings::SettingsLayer::Project(_) => SettingSource::Project,
                labonair_settings::SettingsLayer::Script => {
                    SettingSource::Script(store.script_line_of(field.json_path))
                }
                _ => SettingSource::User,
            },
        }
    }

    /// Write a generated field's value through the explicitly selected layer.
    /// The Settings owner validates project scope again, so the UI never
    /// becomes the security boundary for `.labonair/settings.json`.
    pub(crate) fn set_field_value(
        &mut self,
        json_path: &'static str,
        value: Value,
        cx: &mut Context<Self>,
    ) {
        self.commit_pending_slider(cx);
        if let Some(request) = self.update_field_value(json_path, value, cx) {
            self.queue_settings_write(request, cx);
        }
    }

    pub(super) fn update_field_value(
        &mut self,
        json_path: &'static str,
        value: Value,
        cx: &mut Context<Self>,
    ) -> Option<UserSettingsWrite> {
        let field = self.field_by_path(json_path)?;
        let set = field.set;
        if !cx.has_global::<SettingsStore>() {
            return None;
        }
        let scope = self.scope;
        let result = match scope {
            SettingsScope::User => cx
                .global_mut::<SettingsStore>()
                .update_user_settings_deferred(move |c| {
                    (set)(c, value.clone());
                }),
            SettingsScope::Project => {
                if !labonair_settings::project::is_project_setting_allowed(json_path) {
                    Err(format!(
                        "`{json_path}` is not available in project settings"
                    ))
                } else {
                    cx.global_mut::<SettingsStore>()
                        .update_project_settings_deferred(move |c| {
                            (set)(c, value.clone());
                        })
                }
            }
        };
        match result {
            Err(err) => {
                self.notify_error(cx, "Could not save setting", err);
                None
            }
            Ok(request) => {
                cx.notify();
                request
            }
        }
    }

    /// Clear the layer that currently supplies the field. Reset therefore
    /// reveals the next lower-precedence value instead of materializing a
    /// duplicate default in a higher layer.
    pub(crate) fn reset_field(&mut self, json_path: &'static str, cx: &mut Context<Self>) {
        self.commit_pending_slider(cx);
        let Some(field) = self.field_by_path(json_path) else {
            return;
        };
        if !cx.has_global::<SettingsStore>() {
            return;
        }
        let clear = field.clear;
        let scope = match self.field_source(field, cx) {
            SettingSource::Project => SettingsScope::Project,
            SettingSource::User => SettingsScope::User,
            SettingSource::Default | SettingSource::Script(_) => self.scope,
        };
        let result = match scope {
            SettingsScope::User => cx
                .global_mut::<SettingsStore>()
                .update_user_settings_deferred(clear),
            SettingsScope::Project => {
                if !labonair_settings::project::is_project_setting_allowed(json_path) {
                    self.notify_error(
                        cx,
                        "Could not reset setting",
                        format!("`{json_path}` is not available in project settings"),
                    );
                    return;
                }
                cx.global_mut::<SettingsStore>()
                    .update_project_settings_deferred(clear)
            }
        };
        match result {
            Ok(Some(request)) => self.queue_settings_write(request, cx),
            Ok(None) => {}
            Err(error) => self.notify_error(cx, "Could not reset setting", error),
        }
        cx.notify();
    }

    pub(super) fn queue_settings_write(
        &self,
        request: labonair_settings::UserSettingsWrite,
        cx: &mut Context<Self>,
    ) {
        match enqueue_user_settings_write(request) {
            Ok(receiver) => {
                cx.spawn(async move |this, cx| {
                    let result = cx
                        .background_executor()
                        .spawn(async move {
                            receiver.recv().unwrap_or_else(|_| {
                                Err("settings writer stopped before saving".to_string())
                            })
                        })
                        .await;
                    if let Err(error) = result {
                        let _ = this.update(cx, |this, cx| {
                            this.notify_error(cx, "Could not save setting", error);
                        });
                    }
                })
                .detach();
            }
            Err(error) => self.notify_error(cx, "Could not save setting", error),
        }
    }

    pub(crate) fn toggle_bool(&mut self, field: &AnyField, cx: &mut Context<Self>) {
        let cur = self
            .field_value(field, cx)
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        self.set_field_value(field.json_path, Value::Bool(!cur), cx);
    }

    /// Write an already-clamped `f64` (as produced by the shared
    /// [`labonair_ui_kit::NumberField`]) as a JSON number. Clamping lives in the
    /// primitive, so this function is only the store write.
    pub(crate) fn set_float_field(
        &mut self,
        json_path: &'static str,
        value: f64,
        cx: &mut Context<Self>,
    ) {
        let n = serde_json::Number::from_f64(value).unwrap_or_else(|| serde_json::Number::from(0));
        self.set_field_value(json_path, Value::Number(n), cx);
    }
}
