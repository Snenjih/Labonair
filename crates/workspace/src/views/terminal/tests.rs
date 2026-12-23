#[test]
fn small_wheel_deltas_accumulate_into_whole_lines() {
    let mut rem = 0.0;
    let total: i32 = (0..10)
        .map(|_| super::take_whole_lines(&mut rem, 0.3))
        .sum();
    assert_eq!(total, 3);
    assert_eq!(super::take_whole_lines(&mut rem, -0.4), 0);
    assert_eq!(super::take_whole_lines(&mut rem, -0.7), -1);
}

#[test]
fn only_a_reconnecting_screen_waits_out_the_grace_period() {
    use super::*;
    let early = RECONNECT_GRACE / 2;
    assert!(!screen_visible(LinkPhase::Connecting, early));
    assert!(screen_visible(LinkPhase::Connecting, RECONNECT_GRACE));
    for phase in [
        LinkPhase::HostStopped,
        LinkPhase::SessionEnded,
        LinkPhase::Incompatible,
    ] {
        assert!(screen_visible(phase, Duration::ZERO));
    }
}

#[test]
fn shared_pill_text_shape() {
    use super::*;
    let s = |n, c| HostedAttachmentStatus {
        attached_count: n,
        controls_resize: c,
    };
    assert_eq!(
        shared_pill_text(&s(2, true)),
        ("Shared · 2 views".into(), false)
    );
    assert_eq!(
        shared_pill_text(&s(3, false)),
        ("Shared · 3 views".into(), true)
    );
}

use super::*;

#[test]
fn detect_preview_url_finds_loopback() {
    let lines = vec![
        "  VITE v5.0  ready in 200 ms".to_string(),
        "  ➜  Local:   http://localhost:5173/".to_string(),
        "  ➜  Network: http://192.168.1.5:5173/".to_string(),
    ];
    assert_eq!(
        detect_preview_url(&lines),
        Some("http://localhost:5173".to_string())
    );
    assert_eq!(detect_preview_url(&["no url here".to_string()]), None);
    assert_eq!(
        detect_preview_url(&["listening on http://127.0.0.1:3000".to_string()]),
        Some("http://127.0.0.1:3000".to_string())
    );
}

#[test]
fn detect_preview_url_ignores_a_scheme_without_a_host() {
    for line in [
        "http://",
        "https://",
        "see http:// for details",
        "const PREFIX = \"https://\";",
        "http://...",
        "http://:/",
    ] {
        assert_eq!(detect_preview_url(&[line.to_string()]), None, "{line}");
    }
}

fn ks(key: &str, mods: gpui::Modifiers) -> Keystroke {
    Keystroke {
        modifiers: mods,
        key: key.into(),
        key_char: None,
    }
}

fn bytes(ks: &Keystroke) -> Option<Vec<u8>> {
    key_to_bytes(&keystroke_to_input(ks, false)?, &ModeState::default())
}

#[test]
fn control_letter_maps_to_control_byte() {
    let m = gpui::Modifiers {
        control: true,
        ..Default::default()
    };
    assert_eq!(bytes(&ks("c", m)), Some(vec![0x03]));
}

#[test]
fn named_keys_map_to_expected_sequences() {
    let m = gpui::Modifiers::default();
    assert_eq!(bytes(&ks("enter", m)), Some(vec![b'\r']));
    assert_eq!(bytes(&ks("backspace", m)), Some(vec![0x7f]));
    assert_eq!(bytes(&ks("up", m)), Some(vec![0x1b, b'[', b'A']));
    assert_eq!(bytes(&ks("f5", m)), Some(b"\x1b[15~".to_vec()));
}

#[test]
fn app_cursor_mode_changes_arrow_keys() {
    let mode = ModeState {
        app_cursor: true,
        ..ModeState::default()
    };
    let input = keystroke_to_input(&ks("left", gpui::Modifiers::default()), false).unwrap();
    assert_eq!(key_to_bytes(&input, &mode), Some(vec![0x1b, b'O', b'D']));
}

#[test]
fn option_as_meta_sends_the_base_key_not_the_composed_char() {
    let alt = gpui::Modifiers {
        alt: true,
        ..Default::default()
    };
    let mut k = ks("b", alt);
    k.key_char = Some("\u{222b}".into()); // macOS Option+B
    let input = keystroke_to_input(&k, true).unwrap();
    assert_eq!(
        key_to_bytes(&input, &ModeState::default()),
        Some(vec![0x1b, b'b'])
    );
}

#[test]
fn parsed_keystrokes_encode_like_typed_ones() {
    let enc = |s: &str| bytes(&Keystroke::parse(s).unwrap());
    assert_eq!(enc("ctrl-l"), Some(vec![0x0c]));
    assert_eq!(enc("alt-b"), Some(vec![0x1b, b'b']));
    assert_eq!(enc("shift-a"), Some(vec![b'A']));
    assert_eq!(enc("escape"), Some(vec![0x1b]));
    assert_eq!(enc("cmd-l"), None);
}

#[test]
fn printable_char_passes_through_and_alt_prefixes_escape() {
    let m = gpui::Modifiers::default();
    let mut k = ks("a", m);
    k.key_char = Some("a".into());
    assert_eq!(bytes(&k), Some(vec![b'a']));

    let alt = gpui::Modifiers {
        alt: true,
        ..Default::default()
    };
    let mut k = ks("b", alt);
    k.key_char = Some("b".into());
    assert_eq!(bytes(&k), Some(vec![0x1b, b'b']));
}

#[test]
fn platform_shortcuts_produce_no_pty_bytes() {
    let m = gpui::Modifiers {
        platform: true,
        ..Default::default()
    };
    let mut k = ks("c", m);
    k.key_char = Some("c".into());
    assert_eq!(bytes(&k), None);
}

#[test]
fn minimum_contrast_off_leaves_text_unchanged() {
    let gray = |v| Rgb { r: v, g: v, b: v };
    let mut style = RunStyle {
        fg: gray(40),
        bg: gray(30),
        bold: false,
        italic: false,
        underline: false,
        strikeout: false,
        hidden: false,
    };
    assert_eq!(run_text_color(&style, 1.0), style.fg);
    assert_ne!(run_text_color(&style, 4.5), style.fg);
    style.hidden = true;
    assert_eq!(run_text_color(&style, 4.5), style.bg);
}

#[test]
fn to_hsla_maps_white_and_black() {
    let white = to_hsla(
        Rgb {
            r: 255,
            g: 255,
            b: 255,
        },
        1.0,
    );
    assert!(white.l > 0.99);
    let black = to_hsla(Rgb { r: 0, g: 0, b: 0 }, 1.0);
    assert!(black.l < 0.01);
}
