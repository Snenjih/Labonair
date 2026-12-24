// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The render probe and the shared diagnostics state it reports into.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{div, hsla, AnyElement, App, Context, Global, Hsla, IntoElement, Styled as _, Window};
use labonair_settings::{Settings as _, SettingsStore, WorkspaceSettings};

use crate::recorder::{RenderRecorder, ViewStats};

/// How long a flash stays visible; its opacity fades linearly.
pub const FLASH_DURATION: Duration = Duration::from_millis(300);

/// Strongest flash opacity; the view underneath stays readable.
const FLASH_ALPHA: f32 = 0.35;

struct Inner {
    epoch: Instant,
    overlay: Cell<bool>,
    flash: Cell<bool>,
    flash_color: Cell<Hsla>,
    recorder: RefCell<RenderRecorder>,
    flashes: RefCell<Vec<(&'static str, Instant)>>,
}

/// App-wide diagnostics state, installed by [`init`]. Only this crate mutates
/// it; views reach it through [`render_probe`].
#[derive(Clone)]
pub struct RenderDiagnostics {
    inner: Rc<Inner>,
}

impl Global for RenderDiagnostics {}

impl Default for RenderDiagnostics {
    fn default() -> Self {
        Self::new()
    }
}

impl RenderDiagnostics {
    pub fn new() -> Self {
        Self {
            inner: Rc::new(Inner {
                epoch: Instant::now(),
                overlay: Cell::new(false),
                flash: Cell::new(false),
                flash_color: Cell::new(hsla(0.1, 0.9, 0.55, 1.0)),
                recorder: RefCell::new(RenderRecorder::default()),
                flashes: RefCell::new(Vec::new()),
            }),
        }
    }

    /// Applies the two settings. Turning a mode off drops its collected state
    /// so a later turn-on starts empty.
    pub fn set_modes(&self, overlay: bool, flash: bool) {
        self.inner.overlay.set(overlay);
        self.inner.flash.set(flash);
        if !overlay {
            self.inner.recorder.borrow_mut().reset();
        }
        if !flash {
            self.inner.flashes.borrow_mut().clear();
        }
    }

    pub fn overlay_enabled(&self) -> bool {
        self.inner.overlay.get()
    }

    pub fn flash_enabled(&self) -> bool {
        self.inner.flash.get()
    }

    pub(crate) fn set_flash_color(&self, color: Hsla) {
        self.inner.flash_color.set(color);
    }

    /// The per-view table at this moment.
    pub fn snapshot(&self) -> Vec<ViewStats> {
        let now = self.inner.epoch.elapsed();
        self.inner.recorder.borrow_mut().snapshot(now)
    }

    /// Whether a flash is still fading, so the frame driver keeps drawing.
    pub fn flash_active(&self) -> bool {
        let now = Instant::now();
        self.inner
            .flashes
            .borrow()
            .iter()
            .any(|(_, until)| *until > now)
    }

    /// Starts a probe. `invalidated` runs only when diagnostics are on.
    pub fn begin(&self, view: &'static str, invalidated: impl FnOnce() -> bool) -> RenderProbe {
        if !(self.inner.overlay.get() || self.inner.flash.get()) {
            return RenderProbe { active: None };
        }
        let invalidated = invalidated();
        let started = Instant::now();
        if invalidated && self.inner.flash.get() {
            let until = started + FLASH_DURATION;
            let mut flashes = self.inner.flashes.borrow_mut();
            match flashes.iter_mut().find(|(name, _)| *name == view) {
                Some(entry) => entry.1 = until,
                None => flashes.push((view, until)),
            }
        }
        RenderProbe {
            active: Some(ActiveProbe {
                inner: Rc::clone(&self.inner),
                view,
                started,
                invalidated,
            }),
        }
    }
}

struct ActiveProbe {
    inner: Rc<Inner>,
    view: &'static str,
    started: Instant,
    invalidated: bool,
}

/// Measures one `render` call; recording happens when it drops.
#[must_use = "the probe measures until it is dropped at the end of render"]
pub struct RenderProbe {
    active: Option<ActiveProbe>,
}

impl RenderProbe {
    /// A translucent layer to add as the last child of the view's root while
    /// the view's flash is fading. `None` unless the flash mode is on and the
    /// view was invalidated within [`FLASH_DURATION`]. The layer takes no
    /// pointer input.
    pub fn flash_layer(&self) -> Option<AnyElement> {
        let active = self.active.as_ref()?;
        if !active.inner.flash.get() {
            return None;
        }
        let until = active
            .inner
            .flashes
            .borrow()
            .iter()
            .find(|(name, _)| *name == active.view)
            .map(|(_, until)| *until)?;
        let left = until.checked_duration_since(Instant::now())?;
        let fade = (left.as_secs_f32() / FLASH_DURATION.as_secs_f32()).clamp(0.0, 1.0);
        let color = active.inner.flash_color.get().opacity(FLASH_ALPHA * fade);
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .bg(color)
                .into_any_element(),
        )
    }
}

impl Drop for RenderProbe {
    fn drop(&mut self) {
        let Some(active) = self.active.take() else {
            return;
        };
        if active.inner.overlay.get() {
            active.inner.recorder.borrow_mut().record(
                active.view,
                active.started.duration_since(active.inner.epoch),
                active.started.elapsed(),
                active.invalidated,
            );
        }
    }
}

/// Starts a probe for the view `cx` renders. Call it first in `render` and
/// bind the result to a name so it lives to the end of the function.
pub fn render_probe<V: 'static>(
    view: &'static str,
    window: &Window,
    cx: &Context<V>,
) -> RenderProbe {
    match cx.try_global::<RenderDiagnostics>() {
        Some(diagnostics) => {
            let entity = cx.entity_id();
            diagnostics.begin(view, || window.is_view_dirty(entity))
        }
        None => RenderProbe { active: None },
    }
}

/// Installs the diagnostics state and keeps it in step with the settings.
/// Call once at startup after the settings store exists.
pub fn init(cx: &mut App) {
    if cx.has_global::<RenderDiagnostics>() {
        return;
    }
    cx.set_global(RenderDiagnostics::new());
    sync_with_settings(cx);
    if cx.has_global::<SettingsStore>() {
        cx.observe_global::<SettingsStore>(sync_with_settings)
            .detach();
    }
}

pub(crate) fn sync_with_settings(cx: &mut App) {
    let Some(diagnostics) = cx.try_global::<RenderDiagnostics>().cloned() else {
        return;
    };
    let (overlay, flash) = WorkspaceSettings::try_get(cx).map_or((false, false), |settings| {
        (
            settings.render_diagnostics_overlay(),
            settings.render_diagnostics_flash(),
        )
    });
    diagnostics.set_modes(overlay, flash);
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    #[test]
    fn off_records_nothing_and_skips_the_invalidation_check() {
        let diagnostics = RenderDiagnostics::new();
        let probe = diagnostics.begin("v", || unreachable!("probe must not look at the window"));
        assert!(probe.flash_layer().is_none());
        drop(probe);
        assert!(diagnostics.snapshot().is_empty());
    }

    #[test]
    fn overlay_records_each_render_and_invalidation() {
        let diagnostics = RenderDiagnostics::new();
        diagnostics.set_modes(true, false);
        drop(diagnostics.begin("v", || true));
        drop(diagnostics.begin("v", || false));

        let stats = diagnostics.snapshot();
        assert_eq!(stats.len(), 1);
        assert_eq!((stats[0].renders, stats[0].invalidated), (2, 1));
    }

    #[test]
    fn turning_the_overlay_off_drops_the_collected_rows() {
        let diagnostics = RenderDiagnostics::new();
        diagnostics.set_modes(true, false);
        drop(diagnostics.begin("v", || false));
        diagnostics.set_modes(false, false);
        diagnostics.set_modes(true, false);
        assert!(diagnostics.snapshot().is_empty());
    }

    #[test]
    fn only_an_invalidated_view_flashes() {
        let diagnostics = RenderDiagnostics::new();
        diagnostics.set_modes(false, true);

        let redrawn = diagnostics.begin("quiet", || false);
        assert!(redrawn.flash_layer().is_none());
        assert!(!diagnostics.flash_active());

        let invalidated = diagnostics.begin("hot", || true);
        assert!(invalidated.flash_layer().is_some());
        assert!(diagnostics.flash_active());
        // A later render of the same view that was merely redrawn keeps fading.
        assert!(diagnostics.begin("hot", || false).flash_layer().is_some());
        assert!(diagnostics.begin("quiet", || false).flash_layer().is_none());
    }

    #[test]
    fn flash_mode_alone_does_not_record() {
        let diagnostics = RenderDiagnostics::new();
        diagnostics.set_modes(false, true);
        drop(diagnostics.begin("v", || true));
        assert!(diagnostics.snapshot().is_empty());
    }

    #[gpui::test]
    fn settings_switch_the_modes(cx: &mut TestAppContext) {
        let directory = std::env::temp_dir().join(format!(
            "labonair-render-diagnostics-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&directory).expect("create settings directory");
        let path = directory.join("settings-under-test.json");
        std::fs::write(&path, "{}\n").expect("create settings file");
        cx.update(|cx| {
            cx.set_global(SettingsStore::new(path));
            cx.global_mut::<SettingsStore>()
                .register_setting::<WorkspaceSettings>();
            init(cx);
        });
        let state = |cx: &mut TestAppContext| {
            cx.update(|cx| {
                let d = cx.global::<RenderDiagnostics>();
                (d.overlay_enabled(), d.flash_enabled())
            })
        };
        assert_eq!(state(cx), (false, false), "both modes default to off");

        let set = |cx: &mut TestAppContext, overlay: bool, flash: bool| {
            cx.update(|cx| {
                cx.global_mut::<SettingsStore>()
                    .update_user_settings(|content| {
                        content.workspace.render_diagnostics_overlay = Some(overlay);
                        content.workspace.render_diagnostics_flash = Some(flash);
                    })
                    .expect("settings update");
            });
        };
        set(cx, true, false);
        assert_eq!(state(cx), (true, false));
        set(cx, true, true);
        assert_eq!(state(cx), (true, true));
        set(cx, false, false);
        assert_eq!(state(cx), (false, false));
        std::fs::remove_dir_all(directory).ok();
    }
}
