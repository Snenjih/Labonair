// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Opt-in render diagnostics: how often and how long each view renders.
//!
//! A view takes a [`RenderProbe`] at the top of `render`. While both
//! `workspace.renderDiagnosticsOverlay` and `workspace.renderDiagnosticsFlash`
//! are off, the probe is an empty value and costs one global lookup. While the
//! overlay is on, the probe feeds a sliding-window [`RenderRecorder`] that the
//! [`RenderDiagnosticsOverlay`] shows as a table. While the flash is on, views
//! that were invalidated tint themselves for a moment.
//!
//! Window frames are not per view: GPUI redraws the whole window and re-renders
//! every view without a cached style on each draw. The table therefore keeps
//! two counts: all renders, and the renders of views that were invalidated.

mod overlay;
mod probe;
mod recorder;

pub use overlay::RenderDiagnosticsOverlay;
pub use probe::{init, render_probe, RenderDiagnostics, RenderProbe, FLASH_DURATION};
pub use recorder::{RenderRecorder, ViewStats, WINDOW};
