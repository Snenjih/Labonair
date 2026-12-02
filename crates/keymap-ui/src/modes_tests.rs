// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Headless dispatch tests: a "terminal" view that records what reaches it.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    actions, div, Context, FocusHandle, InteractiveElement, IntoElement, KeyDownEvent, Render,
    Styled, TestAppContext, VisualTestContext,
};
use labonair_keymap::file::{merge_keymaps, parse_keymap_jsonc, KeybindSource};

use super::*;

actions!(mode_test, [Base, Left, Right, Inner, Long]);

#[derive(Clone, Default)]
struct Log(Rc<RefCell<Vec<String>>>);

impl Log {
    fn push(&self, entry: impl Into<String>) {
        self.0.borrow_mut().push(entry.into());
    }
    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.0.borrow_mut())
    }
}

struct Terminal {
    focus: FocusHandle,
    log: Log,
}

impl Render for Terminal {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        macro_rules! record {
            ($el:expr, $($action:ident),*) => {{
                let mut el = $el;
                $(
                    let log = self.log.clone();
                    el = el.on_action(move |_: &$action, _, _| log.push(stringify!($action)));
                )*
                el
            }};
        }
        let log = self.log.clone();
        let el = div()
            .size_full()
            .track_focus(&self.focus)
            .key_context("Terminal")
            .on_key_down(move |event: &KeyDownEvent, _, _| {
                log.push(format!("key {}", event.keystroke.key));
            });
        record!(el, Base, Left, Right, Inner, Long)
    }
}

const KEYMAP: &str = r#"[
  { "bindings": {
      "ctrl-r": ["keymap::EnterMode", "resize"],
      "ctrl-o": ["keymap::EnterMode", {"name": "resize", "once": true}],
      "ctrl-n": ["keymap::EnterMode", "nav"],
      "ctrl-k ctrl-b": "t::Base"
  } },
  { "context": "Terminal", "bindings": { "h": "t::Base" } },
  { "mode": "resize", "exclusive": true, "bindings": {
      "h": "t::Left", "l": "t::Right", "g g": "t::Long",
      "n": ["keymap::EnterMode", "nav"], "ctrl-x": "keymap::ExitAllModes"
  } },
  { "mode": "nav", "bindings": {
      "j": "t::Inner", "escape": "t::Right", "q": "keymap::ExitMode"
  } }
]"#;

fn setup(cx: &mut TestAppContext) -> (Log, &mut VisualTestContext) {
    let log = Log::default();
    let view_log = log.clone();
    let (view, cx) = cx.add_window_view(|_, cx| Terminal {
        focus: cx.focus_handle(),
        log: view_log,
    });
    cx.update(|window, cx| {
        let focus = view.read(cx).focus.clone();
        window.focus(&focus);
        let effective =
            merge_keymaps(&[(KeybindSource::User, &parse_keymap_jsonc(KEYMAP).unwrap())]);
        let entry = |binding: &EffectiveBinding| {
            let action = action_for(binding).unwrap_or_else(|| -> Box<dyn Action> {
                match binding.action.as_str() {
                    "t::Base" => Box::new(Base),
                    "t::Left" => Box::new(Left),
                    "t::Right" => Box::new(Right),
                    "t::Inner" => Box::new(Inner),
                    _ => Box::new(Long),
                }
            });
            let predicate = binding
                .context
                .as_deref()
                .map(|context| Rc::new(gpui::KeyBindingContextPredicate::parse(context).unwrap()));
            Entry {
                key: KeyBinding::load(
                    &binding.keystrokes,
                    action,
                    predicate,
                    false,
                    None,
                    &gpui::DummyKeyboardMapper,
                )
                .unwrap(),
                mode: binding.mode.clone(),
                exclusive: binding.exclusive,
                label: binding.action.clone(),
            }
        };
        let (in_modes, normal): (Vec<_>, Vec<_>) =
            effective.iter().partition(|binding| binding.mode.is_some());
        let normal: Vec<_> = normal.into_iter().map(entry).collect();
        cx.clear_key_bindings();
        cx.bind_keys(normal.iter().map(|entry| entry.key.clone()));
        install(cx, normal, in_modes.into_iter().map(entry).collect());
    });
    cx.run_until_parked();
    (log, cx)
}

fn press(cx: &mut VisualTestContext, keys: &str) {
    for key in keys.split(' ') {
        cx.simulate_keystrokes(key);
        cx.run_until_parked();
    }
}

fn mode(cx: &mut VisualTestContext) -> Option<String> {
    cx.update(|window, cx| active_mode(cx, window.window_handle().window_id()))
}

#[gpui::test]
fn input_passes_outside_modes(cx: &mut TestAppContext) {
    let (log, cx) = setup(cx);
    press(cx, "x l escape h");
    assert_eq!(log.take(), ["key x", "key l", "key escape", "Base"]);
}

#[gpui::test]
fn exclusive_mode_wins_swallows_and_leaves_on_escape(cx: &mut TestAppContext) {
    let (log, cx) = setup(cx);
    press(cx, "ctrl-r");
    assert_eq!(mode(cx).as_deref(), Some("resize"));
    press(cx, "h x ctrl-k l");
    assert_eq!(
        log.take(),
        ["Left", "Right"],
        "mode first, unbound swallowed"
    );
    press(cx, "escape");
    assert_eq!(mode(cx), None);
    press(cx, "x");
    assert_eq!(log.take(), ["key x"], "terminal input is back");
}

#[gpui::test]
fn modes_nest_most_recent_first(cx: &mut TestAppContext) {
    let (log, cx) = setup(cx);
    press(cx, "ctrl-r n");
    assert_eq!(mode(cx).as_deref(), Some("nav"));
    // `nav` is not exclusive: `h` falls to `resize`, which swallows `x`.
    press(cx, "j h x escape");
    assert_eq!(log.take(), ["Inner", "Left", "Right"], "bound escape runs");
    assert_eq!(mode(cx).as_deref(), Some("nav"));
    press(cx, "q");
    assert_eq!(mode(cx).as_deref(), Some("resize"));
    press(cx, "n ctrl-x");
    assert_eq!(mode(cx), None);
}

#[gpui::test]
fn non_exclusive_mode_passes_unbound_keys(cx: &mut TestAppContext) {
    let (log, cx) = setup(cx);
    press(cx, "ctrl-n x h");
    assert_eq!(log.take(), ["key x", "Base"]);
}

#[gpui::test]
fn once_mode_leaves_after_one_binding(cx: &mut TestAppContext) {
    let (log, cx) = setup(cx);
    press(cx, "ctrl-o x");
    assert_eq!(mode(cx).as_deref(), Some("resize"));
    press(cx, "h x");
    assert_eq!(mode(cx), None);
    assert_eq!(log.take(), ["Left", "key x"]);
}

#[gpui::test]
fn chords_work_inside_and_outside_modes_and_are_hinted(cx: &mut TestAppContext) {
    let (log, cx) = setup(cx);
    press(cx, "ctrl-k");
    let (_, next) = cx.update(|window, cx| pending_continuations(window, cx).unwrap());
    assert_eq!(next.len(), 1);
    assert_eq!(next[0].key, "ctrl-b");
    press(cx, "ctrl-b");
    assert_eq!(log.take(), ["Base"]);

    press(cx, "ctrl-r g");
    let (_, next) = cx.update(|window, cx| pending_continuations(window, cx).unwrap());
    assert_eq!(next[0].key, "g");
    press(cx, "g g escape");
    assert_eq!(log.take(), ["Long"]);
    assert_eq!(
        mode(cx).as_deref(),
        Some("resize"),
        "escape cancels the chord"
    );
    assert!(cx.update(|window, cx| pending_continuations(window, cx).is_none()));
    // A broken chord starts over with the new key.
    press(cx, "g h");
    assert_eq!(log.take(), ["Left"]);
}

#[gpui::test]
fn reload_leaves_modes_that_vanished(cx: &mut TestAppContext) {
    let (_, cx) = setup(cx);
    press(cx, "ctrl-r");
    cx.update(|_, cx| install(cx, Vec::new(), Vec::new()));
    assert_eq!(mode(cx), None);
}
