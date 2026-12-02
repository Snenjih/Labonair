// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Running key modes (ADR 0033).
//!
//! A keystroke interceptor resolves keys against a private [`gpui::Keymap`]
//! per mode before the normal keymap sees them. Mode bindings are never put
//! into the global keymap, and outside a mode the interceptor does nothing.

use std::collections::HashMap;
use std::time::Duration;

use gpui::{
    Action, App, BorrowAppContext, Global, KeyBinding, KeyContext, Keymap, Keystroke,
    KeystrokeEvent, Subscription, Task, Window, WindowId,
};
use labonair_keymap::{file::EffectiveBinding, modes as names};

/// Enter the named key mode.
#[derive(Clone, Debug, PartialEq, gpui::Action)]
#[action(namespace = keymap, no_json)]
pub struct EnterMode {
    pub name: String,
    pub once: bool,
}

/// Leave the most recently entered mode.
#[derive(Clone, Debug, PartialEq, gpui::Action)]
#[action(namespace = keymap, no_json)]
pub struct ExitMode;

/// Leave every mode.
#[derive(Clone, Debug, PartialEq, gpui::Action)]
#[action(namespace = keymap, no_json)]
pub struct ExitAllModes;

/// The GPUI action of a keymap-owned mode binding, if it is one.
pub fn action_for(binding: &EffectiveBinding) -> Option<Box<dyn Action>> {
    match binding.action.as_str() {
        names::ENTER_MODE => {
            let arg = names::parse_enter_mode(binding.arg.as_deref()?).ok()?;
            Some(Box::new(EnterMode {
                name: arg.name,
                once: arg.once,
            }))
        }
        names::EXIT_MODE => Some(Box::new(ExitMode)),
        names::EXIT_ALL_MODES => Some(Box::new(ExitAllModes)),
        _ => None,
    }
}

/// One installable binding.
pub struct Entry {
    pub key: KeyBinding,
    pub mode: Option<String>,
    pub exclusive: bool,
    pub label: String,
}

#[derive(Default)]
struct Table {
    keymap: Keymap,
    labels: Vec<(KeyBinding, String)>,
    exclusive: bool,
}

impl Table {
    fn push(&mut self, entry: Entry) {
        self.exclusive |= entry.exclusive;
        self.keymap.add_bindings([entry.key.clone()]);
        self.labels.push((entry.key, entry.label));
    }
}

#[derive(Clone)]
struct Active {
    name: String,
    once: bool,
}

#[derive(Default)]
struct WindowModes {
    /// Oldest first; the last one is checked first.
    stack: Vec<Active>,
    /// Strokes of an unfinished chord inside a mode.
    pending: Vec<Keystroke>,
    timeout: Option<Task<()>>,
}

impl WindowModes {
    fn clear_pending(&mut self) {
        self.pending.clear();
        self.timeout = None;
    }
}

#[derive(Default)]
struct ModeState {
    normal: Table,
    modes: HashMap<String, Table>,
    windows: HashMap<WindowId, WindowModes>,
    /// Window of the latest keystroke: global action handlers get no window.
    key_window: Option<WindowId>,
    _interceptor: Option<Subscription>,
}

impl Global for ModeState {}

/// How long an unfinished chord inside a mode waits, as GPUI does.
const CHORD_TIMEOUT: Duration = Duration::from_secs(1);

/// Install (or replace) the bindings. Called on every keymap (re)load; active
/// modes that no longer exist are left.
pub fn install(cx: &mut App, normal: Vec<Entry>, in_modes: Vec<Entry>) {
    if !cx.has_global::<ModeState>() {
        let interceptor = cx.intercept_keystrokes(intercept);
        cx.set_global(ModeState {
            _interceptor: Some(interceptor),
            ..Default::default()
        });
        cx.on_action(|action: &EnterMode, cx| {
            let (name, once) = (action.name.clone(), action.once);
            with_key_window(cx, move |state, id| state.enter(id, name, once));
        });
        cx.on_action(|_: &ExitMode, cx| {
            with_key_window(cx, |state, id| {
                if let Some(window) = state.windows.get_mut(&id) {
                    window.stack.pop();
                    window.clear_pending();
                }
            });
        });
        cx.on_action(|_: &ExitAllModes, cx| {
            with_key_window(cx, |state, id| {
                state.windows.remove(&id);
            });
        });
    }
    cx.update_global::<ModeState, _>(|state, _| {
        state.normal = Table::default();
        state.modes.clear();
        for entry in normal {
            state.normal.push(entry);
        }
        for entry in in_modes {
            if let Some(name) = entry.mode.clone() {
                state.modes.entry(name).or_default().push(entry);
            }
        }
        let modes = &state.modes;
        for window in state.windows.values_mut() {
            window
                .stack
                .retain(|active| modes.contains_key(&active.name));
            window.clear_pending();
        }
    });
    cx.refresh_windows();
}

/// The most recently entered mode of a window.
pub fn active_mode(cx: &App, window: WindowId) -> Option<String> {
    let state = cx.try_global::<ModeState>()?;
    let active = state.windows.get(&window)?.stack.last()?;
    Some(active.name.clone())
}

fn with_key_window(cx: &mut App, change: impl FnOnce(&mut ModeState, WindowId)) {
    let fallback = cx.active_window().map(|window| window.window_id());
    cx.update_global::<ModeState, _>(|state, _| {
        if let Some(id) = state.key_window.or(fallback) {
            change(state, id);
        }
    });
    // The status item is not drawn while empty, so notifying it is not enough.
    cx.refresh_windows();
}

impl ModeState {
    fn enter(&mut self, window: WindowId, name: String, once: bool) {
        if !self.modes.contains_key(&name) {
            tracing::warn!(mode = %name, "keymap: no bindings for this mode, not entering it");
            return;
        }
        let window = self.windows.entry(window).or_default();
        window.stack.retain(|active| active.name != name);
        window.stack.push(Active { name, once });
        window.clear_pending();
    }

    /// Decide what a keystroke does while modes are active.
    fn resolve(&mut self, id: WindowId, key: &Keystroke, context: &[KeyContext]) -> Outcome {
        let Some(window) = self.windows.get_mut(&id) else {
            return Outcome::Pass;
        };
        if window.stack.is_empty() {
            return Outcome::Pass;
        }
        let escape = key.key == "escape" && !key.modifiers.modified();
        let mut input = std::mem::take(&mut window.pending);
        window.timeout = None;
        let in_chord = !input.is_empty();
        input.push(key.clone());

        for index in (0..window.stack.len()).rev() {
            let active = window.stack[index].clone();
            let Some(table) = self.modes.get(&active.name) else {
                continue;
            };
            let (bindings, pending) = table.keymap.bindings_for_input(&input, context);
            let action = bindings.first().map(|b| b.action().boxed_clone());
            if pending {
                window.pending = input;
                return Outcome::Pending(action.map(|action| (active.name, action)));
            }
            if let Some(action) = action {
                return Outcome::Run(window.fire(&active.name, action));
            }
            if in_chord {
                continue;
            }
            // Only the top mode can be left by Escape: lower ones are reached
            // after it declined the key, and Escape is never declined.
            if escape {
                window.stack.remove(index);
                return Outcome::Swallow;
            }
            if table.exclusive {
                return Outcome::Swallow;
            }
        }
        if !in_chord {
            return Outcome::Pass;
        }
        // The chord broke off: Escape only cancels it; any other key starts
        // over on its own.
        if escape {
            Outcome::Swallow
        } else {
            self.resolve(id, key, context)
        }
    }
}

impl WindowModes {
    /// Apply `once` before `action` runs. `ExitMode` pops by itself.
    fn fire(&mut self, mode: &str, action: Box<dyn Action>) -> Box<dyn Action> {
        if !action.as_any().is::<ExitMode>() {
            self.stack
                .retain(|active| !(active.once && active.name == mode));
        }
        action
    }
}

enum Outcome {
    /// Not a mode key: the normal keymap and the focused view get it.
    Pass,
    Swallow,
    Run(Box<dyn Action>),
    /// A chord prefix, with the shorter binding to run if nothing follows.
    Pending(Option<(String, Box<dyn Action>)>),
}

fn intercept(event: &KeystrokeEvent, window: &mut Window, cx: &mut App) {
    let id = window.window_handle().window_id();
    let in_mode = cx
        .global::<ModeState>()
        .windows
        .get(&id)
        .is_some_and(|modes| !modes.stack.is_empty());
    cx.global_mut::<ModeState>().key_window = Some(id);
    // A chord already pending in the normal keymap is finished there. Releasing
    // a lone modifier arrives as a keystroke of its own and is ignored.
    if !in_mode
        || window.has_pending_keystrokes()
        || matches!(
            event.keystroke.key.as_str(),
            "shift" | "control" | "alt" | "platform" | "function"
        )
    {
        return;
    }
    let outcome = cx
        .global_mut::<ModeState>()
        .resolve(id, &event.keystroke, &event.context_stack);
    match outcome {
        Outcome::Pass => {}
        Outcome::Swallow => cx.stop_propagation(),
        Outcome::Run(action) => {
            cx.stop_propagation();
            window.dispatch_action(action, cx);
        }
        Outcome::Pending(fallback) => {
            cx.stop_propagation();
            let task = window.spawn(cx, async move |cx| {
                cx.background_executor().timer(CHORD_TIMEOUT).await;
                let _ = cx.update(|window, cx| {
                    let state = cx.global_mut::<ModeState>();
                    let Some(modes) = state.windows.get_mut(&id) else {
                        return;
                    };
                    modes.pending.clear();
                    state.key_window = Some(id);
                    if let Some((mode, action)) = fallback {
                        let action = modes.fire(&mode, action);
                        window.dispatch_action(action, cx);
                    }
                    window.refresh();
                });
            });
            if let Some(modes) = cx.global_mut::<ModeState>().windows.get_mut(&id) {
                modes.timeout = Some(task);
            }
        }
    }
    window.refresh();
}

/// One possible next key of the pending chord.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Continuation {
    pub key: String,
    pub label: String,
}

/// The strokes typed so far and what can follow them, for the chord pending in
/// this window (inside a mode or in the normal keymap).
pub(crate) fn pending_continuations(
    window: &Window,
    cx: &App,
) -> Option<(Vec<Keystroke>, Vec<Continuation>)> {
    let state = cx.try_global::<ModeState>()?;
    let modes = state.windows.get(&window.window_handle().window_id());
    let (typed, tables): (Vec<Keystroke>, Vec<&Table>) = match modes {
        Some(modes) if !modes.pending.is_empty() => (
            modes.pending.clone(),
            modes
                .stack
                .iter()
                .rev()
                .filter_map(|active| state.modes.get(&active.name))
                .collect(),
        ),
        _ => (
            window.pending_input_keystrokes()?.to_vec(),
            vec![&state.normal],
        ),
    };
    let context = window.context_stack();
    let mut out: Vec<Continuation> = Vec::new();
    for table in tables {
        // Later bindings take precedence, so they claim a key first.
        for (binding, label) in table.labels.iter().rev() {
            if binding.match_keystrokes(&typed) != Some(true)
                || binding
                    .predicate()
                    .is_some_and(|predicate| predicate.depth_of(&context).is_none())
            {
                continue;
            }
            let rest = &binding.keystrokes()[typed.len()..];
            let Some(next) = rest.first() else {
                continue;
            };
            let key = next.inner().unparse();
            if out.iter().any(|continuation| continuation.key == key) {
                continue;
            }
            let label = if rest.len() > 1 {
                "more keys\u{2026}".to_string()
            } else {
                label.clone()
            };
            out.push(Continuation { key, label });
        }
    }
    out.sort_by(|a, b| a.key.cmp(&b.key));
    (!out.is_empty()).then_some((typed, out))
}

#[cfg(test)]
#[path = "modes_tests.rs"]
mod tests;
