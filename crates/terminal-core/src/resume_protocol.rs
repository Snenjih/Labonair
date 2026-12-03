//! Strict, GPUI-free parsing for the OSC 7577 Program Resume Protocol.
//!
//! Authentication and the timestamp window are checked before any other key
//! is decoded. This distinction matters: unauthenticated input is ignored,
//! while authenticated malformed input invalidates records for its owner.

use base64::{engine::general_purpose, Engine as _};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// Maximum OSC body held by the terminal parser. The wire sequence limit is
/// larger than the protocol's 2048-byte minimum accepted size.
pub const MAX_BODY_BYTES: usize = 8192;
/// The clock skew accepted by the protocol implementation.
pub const TIME_WINDOW_SECS: u64 = 60;

/// Authenticated program-resume request.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ResumeReport {
    pub pid: u32,
    pub time: u64,
    pub argv: Option<Vec<String>>,
    pub cwd: Option<String>,
    pub clear: bool,
}

/// Result of parsing one complete OSC 7577 body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResumeParseResult {
    /// The report was truncated, unauthenticated, stale, future dated, or had
    /// no usable timestamp/owner. It must not change existing records.
    Ignored,
    /// The report authenticated and was timely, but its contents were invalid.
    /// The owner, when representable, must have all of their records removed.
    Rejected {
        owner_pid: Option<u32>,
    },
    Accepted(ResumeReport),
}

/// Build one authenticated OSC 7577 sequence for a program that already has
/// the PTY token. The token is used only to compute the MAC and is never part
/// of the returned bytes.
pub fn build_resume_sequence(report: &ResumeReport, token: &str) -> Result<Vec<u8>, String> {
    if !(22..=64).contains(&token.len())
        || !token
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
    {
        return Err("OSC7577_TOKEN must be 22–64 URL-safe alphanumeric characters".into());
    }
    let mut fields = vec![
        format!("pid={}", report.pid),
        format!("time={}", report.time),
    ];
    if report.clear {
        if report.argv.is_some() {
            return Err("a clear report cannot also include argv".into());
        }
        fields.push("clear=1".into());
    } else {
        let argv = report
            .argv
            .as_ref()
            .ok_or_else(|| "a non-clear report requires argv".to_string())?;
        let encoded = argv
            .iter()
            .map(|arg| general_purpose::STANDARD_NO_PAD.encode(arg.as_bytes()))
            .collect::<Vec<_>>()
            .join(",");
        fields.push(format!("argv={encoded}"));
        if let Some(cwd) = &report.cwd {
            fields.push(format!(
                "cwd={}",
                general_purpose::STANDARD_NO_PAD.encode(cwd.as_bytes())
            ));
        }
    }
    let body = fields.join(":");
    let mut hasher = Sha256::new();
    hasher.update(body.as_bytes());
    hasher.update(b":");
    hasher.update(token.as_bytes());
    let mac = hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    let sequence = format!("\x1b]7577;{body}:mac={mac}\x1b\\");
    match parse_resume_report(
        format!("{body}:mac={mac}").as_bytes(),
        token,
        report.time,
        |_| None,
    ) {
        ResumeParseResult::Accepted(parsed) if &parsed == report => Ok(sequence.into_bytes()),
        _ => Err("resume report is invalid under OSC 7577 rules".into()),
    }
}

/// Authenticate and strictly parse a protocol body, excluding `ESC ] 7577;`
/// and its terminator. `last_time_for_pid` prevents an older report from
/// replacing a newer accepted report for the same owner.
pub fn parse_resume_report(
    body: &[u8],
    token: &str,
    now: u64,
    last_time_for_pid: impl FnOnce(u32) -> Option<u64>,
) -> ResumeParseResult {
    if body == b"?" || body.len() > MAX_BODY_BYTES {
        return ResumeParseResult::Ignored;
    }
    let Some(mac_sep) = body.windows(5).rposition(|window| window == b":mac=") else {
        return ResumeParseResult::Ignored;
    };
    let signed = &body[..mac_sep];
    let supplied_mac = &body[mac_sep + 5..];
    if supplied_mac.len() != 64 || !supplied_mac.iter().all(u8::is_ascii_hexdigit) {
        return ResumeParseResult::Ignored;
    }
    // The specification requires lowercase hexadecimal.
    if supplied_mac.iter().any(u8::is_ascii_uppercase) {
        return ResumeParseResult::Ignored;
    }
    let mut hasher = Sha256::new();
    hasher.update(signed);
    hasher.update(b":");
    hasher.update(token.as_bytes());
    let expected = hasher.finalize();
    let mut diff = 0u8;
    for (pair, expected) in supplied_mac.chunks_exact(2).zip(expected.iter()) {
        let (Some(high), Some(low)) = (hex_nibble(pair[0]), hex_nibble(pair[1])) else {
            return ResumeParseResult::Ignored;
        };
        diff |= ((high << 4) | low) ^ expected;
    }
    if diff != 0 {
        return ResumeParseResult::Ignored;
    }

    // Time is checked before decoding any other key. Missing/invalid/unusable
    // timestamps are ignored per the protocol, even with a valid MAC.
    let Some(raw_time) = raw_field(signed, b"time") else {
        return ResumeParseResult::Ignored;
    };
    let Some(time) = parse_positive_u64(raw_time) else {
        return ResumeParseResult::Ignored;
    };
    if now.abs_diff(time) > TIME_WINDOW_SECS {
        return ResumeParseResult::Ignored;
    }

    let fields = match strict_fields(signed) {
        Ok(fields) => fields,
        Err(owner_pid) => return ResumeParseResult::Rejected { owner_pid },
    };
    let owner_pid = fields
        .get("pid")
        .and_then(|v| parse_positive_u64(v))
        .and_then(|v| u32::try_from(v).ok());
    let Some(pid) = owner_pid else {
        return ResumeParseResult::Rejected { owner_pid: None };
    };
    if last_time_for_pid(pid).is_some_and(|last| time < last) {
        return ResumeParseResult::Ignored;
    }

    let known: HashSet<&str> = ["pid", "time", "argv", "cwd", "clear", "need"]
        .into_iter()
        .collect();
    if let Some(need) = fields.get("need") {
        for required in need.split(|b| *b == b',') {
            let Ok(key) = std::str::from_utf8(required) else {
                return ResumeParseResult::Rejected { owner_pid };
            };
            if key.is_empty() || !known.contains(key) {
                return ResumeParseResult::Rejected { owner_pid };
            }
        }
    }
    if fields.keys().any(|key| !known.contains(key.as_str())) {
        // Unknown keys are ignored unless they are named by `need`.
    }

    let has_argv = fields.contains_key("argv");
    let has_clear = fields.contains_key("clear");
    if has_argv == has_clear {
        return ResumeParseResult::Rejected { owner_pid };
    }
    if has_clear && fields.get("clear").is_none_or(|value| value != b"1") {
        return ResumeParseResult::Rejected { owner_pid };
    }

    let argv = if has_argv {
        match decode_argv(fields.get("argv").map_or(&[], Vec::as_slice)) {
            Some(argv) => Some(argv),
            None => return ResumeParseResult::Rejected { owner_pid },
        }
    } else {
        None
    };
    let cwd = match fields.get("cwd") {
        Some(encoded) => match decode_text(encoded) {
            Some(path) if Path::new(&path).is_absolute() => Some(path),
            _ => return ResumeParseResult::Rejected { owner_pid },
        },
        None => None,
    };
    ResumeParseResult::Accepted(ResumeReport {
        pid,
        time,
        argv,
        cwd,
        clear: has_clear,
    })
}

fn raw_field<'a>(body: &'a [u8], key: &[u8]) -> Option<&'a [u8]> {
    body.split(|byte| *byte == b':').find_map(|pair| {
        let eq = pair.iter().position(|byte| *byte == b'=')?;
        let (candidate, value_with_eq) = pair.split_at(eq);
        (candidate == key).then_some(&value_with_eq[1..])
    })
}

fn strict_fields(body: &[u8]) -> Result<HashMap<String, Vec<u8>>, Option<u32>> {
    let mut fields = HashMap::new();
    let mut owner_pid = None;
    for pair in body.split(|byte| *byte == b':') {
        let Some(eq) = pair.iter().position(|byte| *byte == b'=') else {
            return Err(owner_pid);
        };
        let (key, value_with_eq) = pair.split_at(eq);
        let value = &value_with_eq[1..];
        if key.is_empty()
            || !key.iter().all(u8::is_ascii_lowercase)
            || !value
                .iter()
                .all(|byte| byte.is_ascii_alphanumeric() || b"_.,+/=-".contains(byte))
        {
            return Err(owner_pid);
        }
        if key == b"pid" {
            owner_pid = parse_positive_u64(value).and_then(|pid| u32::try_from(pid).ok());
        }
        let Ok(key) = std::str::from_utf8(key) else {
            return Err(owner_pid);
        };
        if fields.insert(key.to_owned(), value.to_vec()).is_some() {
            return Err(owner_pid);
        }
    }
    if !fields.contains_key("pid") || !fields.contains_key("time") {
        return Err(owner_pid);
    }
    Ok(fields)
}

fn parse_positive_u64(value: &[u8]) -> Option<u64> {
    if value.is_empty() || value[0] == b'0' || !value.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(value).ok()?.parse().ok()
}

fn decode_argv(encoded: &[u8]) -> Option<Vec<String>> {
    let mut values = Vec::new();
    for value in encoded.split(|byte| *byte == b',') {
        let text = decode_text(value)?;
        if values.is_empty()
            && (text.is_empty()
                || (!Path::new(&text).is_absolute()
                    && (text.starts_with('-') || text.contains('/'))))
        {
            return None;
        }
        values.push(text);
        if values.len() > 64 {
            return None;
        }
    }
    (!values.is_empty()).then_some(values)
}

fn decode_text(encoded: &[u8]) -> Option<String> {
    let encoded = std::str::from_utf8(encoded).ok()?;
    let bytes = if encoded.contains('=') {
        general_purpose::STANDARD.decode(encoded).ok()?
    } else {
        general_purpose::STANDARD_NO_PAD.decode(encoded).ok()?
    };
    let text = String::from_utf8(bytes).ok()?;
    (!text.chars().any(char::is_control)).then_some(text)
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "dummy-token-replace-me";

    fn signed(body: &str) -> String {
        let mut hasher = Sha256::new();
        hasher.update(body.as_bytes());
        hasher.update(b":");
        hasher.update(TOKEN.as_bytes());
        let mac = hasher
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        format!("{body}:mac={mac}")
    }

    #[test]
    fn accepts_official_neovim_vector() {
        let body = b"pid=74877:time=1795543200:argv=bnZpbQ==,LVM=,L2hvbWUvdXNlci8ubG9jYWwvc3RhdGUvbnZpbS9zZXNzaW9ucy84ZjJjMWQudmlt:mac=9dbb99bfb856749a87563839d7ce9062818d78cf25909db93f309e0cd3b1909b";
        assert_eq!(
            parse_resume_report(body, TOKEN, 1795543200, |_| None),
            ResumeParseResult::Accepted(ResumeReport {
                pid: 74877,
                time: 1795543200,
                argv: Some(vec![
                    "nvim".into(),
                    "-S".into(),
                    "/home/user/.local/state/nvim/sessions/8f2c1d.vim".into()
                ]),
                cwd: None,
                clear: false,
            })
        );
    }

    #[test]
    fn accepts_official_clear_vector() {
        let body = b"pid=74877:time=1795543200:clear=1:mac=c30603369f98fef581a4098be889175b0c74f0641e49f8b25f4326cb38f97c93";
        assert_eq!(
            parse_resume_report(body, TOKEN, 1795543200, |_| None),
            ResumeParseResult::Accepted(ResumeReport {
                pid: 74877,
                time: 1795543200,
                argv: None,
                cwd: None,
                clear: true,
            })
        );
    }

    #[test]
    fn ignores_wrong_mac_and_stale_time_without_mutating_owner() {
        let body = b"pid=74877:time=1795543200:argv=bnZpbQ==:mac=0000000000000000000000000000000000000000000000000000000000000000";
        assert_eq!(
            parse_resume_report(body, TOKEN, 1795543200, |_| None),
            ResumeParseResult::Ignored
        );
        let valid = b"pid=74877:time=1795543200:argv=bnZpbQ==:mac=5b9e62759f2280f3289ef36bbf972b3dfe1c115a32ca29ecadab1e94b4cc476a";
        assert_eq!(
            parse_resume_report(valid, TOKEN, 1795544000, |_| None),
            ResumeParseResult::Ignored
        );
    }

    #[test]
    fn rejects_authenticated_relative_executable_and_preserves_owner_identity() {
        let body = signed("pid=74877:time=1795543200:argv=Li9ydW4uc2g=");
        assert_eq!(
            parse_resume_report(body.as_bytes(), TOKEN, 1795543200, |_| None),
            ResumeParseResult::Rejected {
                owner_pid: Some(74877)
            }
        );
    }

    #[test]
    fn authenticated_invalid_reports_reject_and_unknown_optional_keys_are_ignored() {
        for invalid in [
            "pid=74877:time=1795543200:argv=bnZpbQ==:clear=1",
            "pid=74877:time=1795543200:argv=bnZpbQ==:argv=bnZpbQ==",
            "pid=74877:time=1795543200:argv=bnZpbQ==:cwd=cHJvamVjdA==",
            "pid=74877:time=1795543200:argv=bnZpbQ==:need=later",
        ] {
            let body = signed(invalid);
            assert_eq!(
                parse_resume_report(body.as_bytes(), TOKEN, 1795543200, |_| None),
                ResumeParseResult::Rejected {
                    owner_pid: Some(74877)
                },
                "{invalid}"
            );
        }
        let body = signed("pid=74877:time=1795543200:argv=bnZpbQ==:future=value");
        assert!(matches!(
            parse_resume_report(body.as_bytes(), TOKEN, 1795543200, |_| None),
            ResumeParseResult::Accepted(_)
        ));
    }

    #[test]
    fn authenticated_report_with_older_owner_time_is_ignored() {
        let body = signed("pid=74877:time=1795543200:argv=bnZpbQ==");
        assert_eq!(
            parse_resume_report(body.as_bytes(), TOKEN, 1795543200, |_| Some(1795543201)),
            ResumeParseResult::Ignored
        );
    }

    #[test]
    fn sequence_builder_round_trips_without_exposing_token() {
        let report = ResumeReport {
            pid: 74877,
            time: 1795543200,
            argv: Some(vec!["nvim".into(), "--session".into(), "a b.vim".into()]),
            cwd: Some("/tmp/project".into()),
            clear: false,
        };
        let sequence = build_resume_sequence(&report, "1234567890123456789012")
            .expect("build report sequence");
        assert!(sequence.starts_with(b"\x1b]7577;"));
        assert!(sequence.ends_with(b"\x1b\\"));
        assert!(!sequence
            .windows(b"1234567890123456789012".len())
            .any(|window| window == b"1234567890123456789012"));
        let body = std::str::from_utf8(&sequence[7..sequence.len() - 2]).expect("OSC body");
        assert!(matches!(
            parse_resume_report(
                body.as_bytes(),
                "1234567890123456789012",
                report.time,
                |_| None
            ),
            ResumeParseResult::Accepted(_)
        ));
        assert!(body.contains("argv="));
    }
}
