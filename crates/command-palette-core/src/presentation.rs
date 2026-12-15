//! The GPUI values palette and workspace views share without depending on the
//! palette view.

use gpui::App;
use labonair_commands_core::{keystroke_tokens, CommandContext, CommandId};

/// One open tab, as the host workspace exposes it.
#[derive(Clone, Debug)]
pub struct PaletteTabRow {
    pub id: String,
    pub label: String,
    pub kind_title: String,
    pub is_ssh: bool,
}

/// The workspace surface the palette view reads.
pub trait PaletteWorkspace {
    /// The active tab's [`CommandContext`], if it maps to one.
    fn palette_active_context(&self, cx: &App) -> Option<CommandContext>;
    /// Every open tab.
    fn palette_tab_rows(&self, cx: &App) -> Vec<PaletteTabRow>;
}

/// GPUI-facing publication of the effective keymap. The keymap domain stays
/// UI-free; this wrapper is an adapter consumed by palette/statusbar views.
#[derive(Debug, Clone, Default)]
pub struct KeybindDisplay {
    /// Canonical display lookup keyed by the command identity.
    pub by_command: std::collections::HashMap<CommandId, Option<String>>,
}

impl KeybindDisplay {
    /// Return display tokens for a command. `None` in the map means explicitly
    /// unbound; an absent entry uses the supplied descriptor fallback.
    pub fn keys_for(&self, command: CommandId, fallback: Option<&str>) -> Vec<String> {
        let binding = match self.by_command.get(&command) {
            Some(binding) => binding.as_deref(),
            None => fallback,
        };
        binding.map(keystroke_tokens).unwrap_or_default()
    }
}

impl gpui::Global for KeybindDisplay {}
