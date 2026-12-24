// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The `PaneUi` controller: window-local interaction state of the pane area,
//! all runtime only: zoom, drag-over, enter/move/leave transitions, hover and
//! the measured pane bounds.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{Bounds, Pixels, Point};

use crate::pane::PaneId;
use crate::pane_drop::PaneDnd;
use crate::pane_motion::PaneMotion;
use crate::zoom::ZoomState;

#[derive(Default)]
pub(crate) struct PaneUi {
    /// Per-tab zoom overlay.
    pub(crate) zoom: ZoomState,
    /// The pane created by the last split: the only one that fades in (the
    /// split source must stay visible, it was fullscreen a frame ago).
    pub(crate) fresh_pane: Option<PaneId>,
    /// Drag-over state of tab / pane drags (drop zones, tab hints).
    pub(crate) dnd: PaneDnd,
    /// Last pointer position seen over a pane (`focus_follows_mouse`).
    pub(crate) hover_pointer: Option<Point<Pixels>>,
    /// Pane area of the active tab in window coordinates, measured during
    /// paint and read by split / focus / resize logic.
    pub(crate) area: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// Open/move/close transition state of each tab's panes.
    pub(crate) motion: HashMap<u64, PaneMotion>,
    /// Window-local recency of panes for each tab's stacked icon display.
    pub(crate) icon_recency: HashMap<u64, Vec<PaneId>>,
}
