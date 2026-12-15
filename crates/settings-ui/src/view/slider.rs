// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Slider state, keyboard steps, live settings updates, and coalesced writes.

use super::*;

const SLIDER_COMMIT_DELAY: std::time::Duration = std::time::Duration::from_millis(120);

impl SettingsView {
    /// The slider entity of `field`, created on first use and re-synced to the
    /// stored value whenever the user is not mid-drag (a Reset or an external
    /// edit moves the thumb).
    pub(crate) fn slider_state(
        &mut self,
        field: &AnyField,
        current: f64,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<SliderState>> {
        let FieldControl::Slider {
            min,
            max,
            intervals,
            ticks,
            ..
        } = field.control
        else {
            return None;
        };
        let mut scale = SliderScale::new(min, max, intervals);
        if ticks {
            scale = scale.with_ticks();
        }
        let key = field.json_path;
        if let Some(state) = self.slider_states.get(key).cloned() {
            let shown = state.read(cx).value();
            if (shown - current).abs() > scale.step() / 2.0 {
                state.update(cx, |state, cx| state.set_value(current, cx));
            }
            return Some(state);
        }
        let state = cx.new(|_| SliderState::new(scale, current));
        let subscription = cx.subscribe(&state, move |this, _, event: &SliderEvent, cx| {
            let SliderEvent::Change(value) = event;
            this.queue_slider_value(key, *value, cx);
        });
        self._slider_subscriptions.push(subscription);
        self.slider_states.insert(key, state.clone());
        Some(state)
    }

    fn queue_slider_value(&mut self, key: &'static str, value: f64, cx: &mut Context<Self>) {
        if let Some(json) = self.slider_json_value(key, value) {
            if let Some(request) = self.update_field_value(key, json, cx) {
                match self.pending_slider_write.take() {
                    Some(mut pending) => {
                        let mut request = Some(request);
                        if pending.merge(&mut request) {
                            self.pending_slider_write = Some(pending);
                        } else {
                            self.queue_settings_write(pending, cx);
                            self.pending_slider_write = request;
                        }
                    }
                    None => self.pending_slider_write = Some(request),
                }
            }
        }
        self.slider_commit = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SLIDER_COMMIT_DELAY).await;
            let _ = this.update(cx, |this, cx| this.commit_pending_slider(cx));
        });
    }

    pub(crate) fn commit_pending_slider(&mut self, cx: &mut Context<Self>) {
        let Some(request) = self.pending_slider_write.take() else {
            return;
        };
        self.slider_commit = Task::ready(());
        self.queue_settings_write(request, cx);
    }

    fn slider_json_value(&self, key: &'static str, value: f64) -> Option<Value> {
        let Some(FieldControl::Slider { min, max, int, .. }) =
            self.field_by_path(key).map(|field| field.control)
        else {
            return None;
        };
        let value = value.clamp(min, max);
        Some(if int {
            Value::from(value.round() as i64)
        } else {
            Value::from((value * 100.0).round() / 100.0)
        })
    }

    fn write_slider_value(&mut self, key: &'static str, value: f64, cx: &mut Context<Self>) {
        if let Some(json) = self.slider_json_value(key, value) {
            self.set_field_value(key, json, cx);
        }
    }

    pub(crate) fn step_slider(
        &mut self,
        key: &'static str,
        direction: f64,
        cx: &mut Context<Self>,
    ) {
        let Some(field) = self.field_by_path(key).copied() else {
            return;
        };
        let FieldControl::Slider {
            min,
            max,
            intervals,
            ..
        } = field.control
        else {
            return;
        };
        let current = self
            .field_value(&field, cx)
            .and_then(|value| value.as_f64())
            .unwrap_or(min);
        self.write_slider_value(
            key,
            current + direction * (max - min) / intervals as f64,
            cx,
        );
    }
}
