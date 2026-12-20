// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Typed services consumed by the Settings UI.
//!
//! The Settings window is a value editor, not a backend integration hub.
//! These small contracts let the owning modules provide the few imperative
//! operations that a settings surface genuinely needs without exposing their
//! application state or storage types to this crate.

use gpui::AnyElement;
use gpui::{App, Window};
pub use labonair_settings::{
    SettingsSurface, SettingsSurfaceContribution, SettingsSurfaceId, SettingsSurfacePage,
    SettingsSurfaceRegistry,
};
use labonair_ui_kit::Palette;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::Arc;

/// A service operation that can run away from the GPUI foreground thread.
pub type ServiceFuture<T> = Pin<Box<dyn Future<Output = Result<T, String>> + Send + 'static>>;

/// System-font discovery contract used by the generic font-family field.
pub trait SystemFontService: Send + Sync {
    fn list(&self) -> ServiceFuture<Vec<String>>;
}

/// Whether the detached session host (ADR 0006) is up, as the Settings status
/// block reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackgroundHostStatus {
    NotRunning,
    Running,
    /// A host process exists but does not answer; restarting it kills it.
    Unresponsive {
        pid: u32,
    },
    /// The host could not be started or keeps stopping.
    Failed {
        reason: String,
    },
    /// A host speaking another API revision is running (ADR 0006). An older host
    /// can be restarted (`sessions` end); a newer one must not be touched, the
    /// app has to be updated.
    Incompatible {
        build_id: String,
        sessions: u32,
        /// The direction-specific sentence to show.
        notice: String,
        /// Whether Restart / Stop may be offered.
        restartable: bool,
    },
}

/// One session living in the background host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackgroundHostSession {
    pub id: u64,
    pub label: Option<String>,
    pub cwd: Option<String>,
    /// Foreground job when it is not the shell.
    pub foreground: Option<String>,
    pub attached: bool,
    pub attached_count: u32,
    pub exited: bool,
}

/// What the status block shows; one poll of the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackgroundHostSnapshot {
    pub status: BackgroundHostStatus,
    /// Host version line and app version, ready to show.
    pub versions: String,
    /// Unix milliseconds; `None` when the host does not report it.
    pub started_at: Option<u64>,
    pub sessions: Vec<BackgroundHostSession>,
}

/// The imperative side of the "Background host" status block. Every call may
/// block on the host's socket: implementations must not do that on the calling
/// thread (the futures run on the tokio runtime).
pub trait BackgroundHostService: Send + Sync {
    fn snapshot(&self) -> ServiceFuture<BackgroundHostSnapshot>;
    fn kill(&self, id: u64) -> ServiceFuture<()>;
    /// Acknowledge every exited session so the host forgets it.
    fn remove_exited(&self) -> ServiceFuture<()>;
}

#[derive(Clone, Copy)]
pub enum SettingsFileTarget {
    User,
    Project,
    Script,
}

type SettingsFileOpener = Rc<dyn Fn(SettingsFileTarget, &mut Window, &mut App)>;

/// The imperative services injected into a Settings window by the
/// composition root. Settings UI owns neither implementation.
#[derive(Clone)]
pub struct SettingsServices {
    pub fonts: Arc<dyn SystemFontService>,
    open_settings_file: SettingsFileOpener,
    surfaces: SettingsSurfaceRegistry,
    background_host: Option<Arc<dyn BackgroundHostService>>,
    about: Option<AboutService>,
    pub(crate) tab_preview: Option<TabPreview>,
}

/// The tab chrome sample, rendered by the module that owns the tabs.
type TabPreview = fn(Palette, &App) -> AnyElement;

/// What the General page's About card needs from the composition root: the
/// running version and the one imperative action (the updater is not owned
/// by Settings).
#[derive(Clone)]
pub struct AboutService {
    pub version: String,
    check_for_updates: Rc<dyn Fn(&mut App)>,
}

impl SettingsServices {
    pub fn new(
        fonts: Arc<dyn SystemFontService>,
        open_settings_file: impl Fn(SettingsFileTarget, &mut Window, &mut App) + 'static,
        surfaces: SettingsSurfaceRegistry,
    ) -> Self {
        Self {
            fonts,
            open_settings_file: Rc::new(open_settings_file),
            surfaces,
            background_host: None,
            about: None,
            tab_preview: None,
        }
    }

    /// Provide the live sample shown on the tab settings pages.
    pub fn with_tab_preview(mut self, preview: fn(Palette, &App) -> AnyElement) -> Self {
        self.tab_preview = Some(preview);
        self
    }

    /// Provide the About card's version and "Check for updates" action.
    pub fn with_about(
        mut self,
        version: impl Into<String>,
        check_for_updates: impl Fn(&mut App) + 'static,
    ) -> Self {
        self.about = Some(AboutService {
            version: version.into(),
            check_for_updates: Rc::new(check_for_updates),
        });
        self
    }

    pub fn about(&self) -> Option<&AboutService> {
        self.about.as_ref()
    }

    /// Provide the background-host status block (unix composition roots only;
    /// without it the block is not shown).
    pub fn with_background_host(mut self, service: Arc<dyn BackgroundHostService>) -> Self {
        self.background_host = Some(service);
        self
    }

    pub fn background_host(&self) -> Option<Arc<dyn BackgroundHostService>> {
        self.background_host.clone()
    }

    pub(crate) fn open_settings_file(
        &self,
        target: SettingsFileTarget,
        window: &mut Window,
        cx: &mut App,
    ) {
        (self.open_settings_file)(target, window, cx);
    }

    pub fn surfaces(&self) -> Vec<SettingsSurface> {
        self.surfaces.surfaces()
    }

    pub fn surface(&self, id: SettingsSurfaceId) -> Option<SettingsSurface> {
        self.surfaces.surface(id)
    }

    /// The embedded view of an inline-capable owner surface (see
    /// [`SettingsSurfaceMode::Inline`]); `None` for link-only or unknown ids.
    pub fn inline_surface(
        &self,
        id: SettingsSurfaceId,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<gpui::AnyView> {
        self.surfaces.inline_view(id, window, cx)
    }

    pub(crate) fn open_surface(&self, id: SettingsSurfaceId, cx: &mut App) -> Result<(), String> {
        self.surfaces.open(id, cx)
    }
}

impl AboutService {
    pub(crate) fn check_for_updates(&self, cx: &mut App) {
        (self.check_for_updates)(cx);
    }
}
