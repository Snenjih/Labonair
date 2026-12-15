// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

use std::collections::HashMap;
use std::rc::Rc;

use gpui::{App, Global};
use labonair_commands_core::PreviewRequest;

type PreviewHandler = Rc<dyn Fn(&PreviewRequest, &mut App)>;

/// Preview handlers keyed by `(owner, kind)`. Exactly one handler exists per
/// key so a request has one owner.
#[derive(Clone, Default)]
pub struct PreviewHandlerRegistry {
    handlers: HashMap<(&'static str, &'static str), PreviewHandler>,
}

impl Global for PreviewHandlerRegistry {}

impl PreviewHandlerRegistry {
    /// Register the handler for `(owner, kind)`. A second registration for the
    /// same key is rejected and returned as the error.
    pub fn register(
        &mut self,
        owner: &'static str,
        kind: &'static str,
        handler: impl Fn(&PreviewRequest, &mut App) + 'static,
    ) -> Result<(), (&'static str, &'static str)> {
        let key = (owner, kind);
        if self.handlers.contains_key(&key) {
            return Err(key);
        }
        self.handlers.insert(key, Rc::new(handler));
        Ok(())
    }

    /// Route `request` to its handler. Returns whether one existed.
    pub fn dispatch(&self, request: &PreviewRequest, cx: &mut App) -> bool {
        match self.handlers.get(&(request.owner, request.kind)) {
            Some(handler) => {
                handler(request, cx);
                true
            }
            None => false,
        }
    }
}
