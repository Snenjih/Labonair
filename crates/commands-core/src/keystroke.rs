//! Display form of keystroke strings.

/// Split a GPUI keystroke string (`"cmd-shift-p"`, `"cmd--"`) into display
/// tokens (`["\u{2318}", "\u{21e7}", "P"]`) — the modifier glyphs the keymap
/// UI and command palette render right-aligned.
pub fn keystroke_tokens(binding: &str) -> Vec<String> {
    let mut parts: Vec<&str> = binding.split('-').filter(|s| !s.is_empty()).collect();
    let key = if binding.ends_with("--") {
        parts.pop();
        "-".to_string()
    } else {
        parts.pop().unwrap_or("").to_string()
    };
    let mut out: Vec<String> = parts
        .iter()
        .map(|m| match *m {
            "ctrl" | "control" => "\u{2303}".to_string(),
            "alt" | "option" => "\u{2325}".to_string(),
            "shift" => "\u{21e7}".to_string(),
            "cmd" | "super" | "platform" | "win" => "\u{2318}".to_string(),
            other => other.to_string(),
        })
        .collect();
    if !key.is_empty() {
        out.push(if key.chars().count() == 1 {
            key.to_uppercase()
        } else {
            key
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keystroke_tokens_render_modifier_glyphs() {
        assert_eq!(
            keystroke_tokens("cmd-shift-p"),
            ["\u{2318}", "\u{21e7}", "P"]
        );
        assert_eq!(keystroke_tokens("ctrl-tab"), ["\u{2303}", "tab"]);
        assert_eq!(keystroke_tokens("cmd-b"), ["\u{2318}", "B"]);
    }
}
