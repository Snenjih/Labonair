use std::sync::mpsc::SyncSender;
use std::sync::{Arc, Mutex};

use alacritty_terminal::event::{Event as AlacEvent, EventListener};
use alacritty_terminal::vte::ansi::Rgb;

use super::{send_event, TerminalEvent};

/// A palette index (0–255, 256 foreground, 257 background, 258 cursor) and the
/// formatter that turns its color into the reply escape sequence.
pub(super) type ColorRequest = (usize, Arc<dyn Fn(Rgb) -> String + Sync + Send + 'static>);

/// [`EventListener`] that forwards [`alacritty_terminal`] events onto an
/// [`mpsc`](std::sync::mpsc) channel as [`TerminalEvent`]s. Cloneable and
/// `Send` so it can live inside a `Term` that moves between threads.
#[derive(Clone)]
pub struct EventProxy {
    tx: SyncSender<TerminalEvent>,
    /// Bytes the emulator wants written back to the PTY (DA/DSR replies).
    pty_out: Arc<Mutex<Vec<u8>>>,
    /// OSC 4/10/11/12 color queries awaiting an answer.
    color_requests: Arc<Mutex<Vec<ColorRequest>>>,
}

impl EventProxy {
    pub(super) fn new(
        tx: SyncSender<TerminalEvent>,
        pty_out: Arc<Mutex<Vec<u8>>>,
        color_requests: Arc<Mutex<Vec<ColorRequest>>>,
    ) -> Self {
        Self {
            tx,
            pty_out,
            color_requests,
        }
    }
}

impl EventListener for EventProxy {
    fn send_event(&self, event: AlacEvent) {
        let mapped = match event {
            AlacEvent::Wakeup => TerminalEvent::Wakeup,
            AlacEvent::Title(t) => TerminalEvent::Title(t),
            AlacEvent::ResetTitle => TerminalEvent::ResetTitle,
            AlacEvent::Bell => TerminalEvent::Bell,
            AlacEvent::Exit => TerminalEvent::Exit,
            AlacEvent::ChildExit(code) => TerminalEvent::ChildExit(code),
            AlacEvent::PtyWrite(text) => {
                if let Ok(mut buf) = self.pty_out.lock() {
                    buf.extend_from_slice(text.as_bytes());
                }
                send_event(&self.tx, TerminalEvent::Wakeup);
                return;
            }
            AlacEvent::MouseCursorDirty => TerminalEvent::MouseCursorDirty,
            // macOS has a single clipboard, so the primary selection ('p'/'s') maps to it too.
            AlacEvent::ClipboardStore(_, text) => TerminalEvent::ClipboardStore(text),
            AlacEvent::ColorRequest(index, format) => {
                if let Ok(mut queue) = self.color_requests.lock() {
                    queue.push((index, format));
                }
                return;
            }
            // Not needed by the current renderer / backend logic.
            AlacEvent::CursorBlinkingChange
            | AlacEvent::ClipboardLoad(..)
            | AlacEvent::TextAreaSizeRequest(_) => return,
        };
        send_event(&self.tx, mapped);
    }
}
