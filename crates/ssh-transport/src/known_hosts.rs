//! Reads and rewrites the user's OpenSSH `known_hosts` file for host-key trust.

/// Result of checking a server's host key against `known_hosts`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KnownHostStatus {
    Match,
    Mismatch,
    NotFound,
}

/// Checks `pubkey` against the keys recorded for `host_address:port`. Any
/// recorded key that is not `pubkey`, whatever its algorithm, is a mismatch.
/// A port other than 22 without an entry of its own falls back to the bare
/// host name, where only a key of the same algorithm can contradict. A file
/// that exists but cannot be read or parsed is an error, never "not found".
pub(crate) fn check_known_host(
    path: &std::path::Path,
    host_address: &str,
    port: u16,
    pubkey: &russh::keys::PublicKey,
) -> Result<KnownHostStatus, String> {
    let failed = |e: String| format!("cannot verify host key, {}: {e}", path.display());
    // russh reports a file it cannot open as empty, so readability is checked here.
    match std::fs::read(path) {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(KnownHostStatus::NotFound),
        Err(e) => return Err(failed(e.to_string())),
    }
    let recorded = |port| {
        russh::keys::known_hosts::known_host_keys_path(host_address, port, path)
            .map_err(|e| failed(e.to_string()))
    };
    let own = recorded(port)?;
    if !own.is_empty() {
        return Ok(if own.iter().any(|(_, key)| key == pubkey) {
            KnownHostStatus::Match
        } else {
            KnownHostStatus::Mismatch
        });
    }
    if port != 22 {
        let bare = recorded(22)?;
        if bare.iter().any(|(_, key)| key == pubkey) {
            return Ok(KnownHostStatus::Match);
        }
        if bare
            .iter()
            .any(|(_, key)| key.algorithm() == pubkey.algorithm())
        {
            return Ok(KnownHostStatus::Mismatch);
        }
    }
    Ok(KnownHostStatus::NotFound)
}

/// Replaces what `known_hosts` records for exactly this host and port. The
/// old entry is dropped and the new one added in a single atomic rewrite, so
/// a failure never leaves the host without its recorded key.
pub(crate) fn replace_known_host(
    path: &std::path::Path,
    host_address: &str,
    port: u16,
    pubkey: &russh::keys::PublicKey,
) -> Result<(), String> {
    let name = if port == 22 {
        host_address.to_string()
    } else {
        format!("[{host_address}]:{port}")
    };
    let failed = |e: String| format!("cannot update known_hosts {}: {e}", path.display());
    let content = match std::fs::read_to_string(path) {
        Ok(content) => content,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(failed(e.to_string())),
    };
    let key = pubkey.to_openssh().map_err(|e| failed(e.to_string()))?;
    let mut rewritten = without_host(&content, &name);
    rewritten.push_str(&format!("{name} {key}\n"));
    labonair_util::fs::atomic_write(path, rewritten.as_bytes(), None)
        .map_err(|e| failed(e.to_string()))
}

/// Whether one `known_hosts` host pattern names `name`. Hashed patterns are
/// `|1|base64(salt)|base64(HMAC-SHA1(salt, name))`.
fn names_host(pattern: &str, name: &str) -> bool {
    use base64::Engine as _;
    use hmac::{Hmac, KeyInit as _, Mac as _};
    let Some(hashed) = pattern.strip_prefix("|1|") else {
        return pattern == name;
    };
    let decode = |part: &str| base64::engine::general_purpose::STANDARD.decode(part).ok();
    let Some((salt, hash)) = hashed
        .split_once('|')
        .and_then(|(salt, hash)| Some((decode(salt)?, decode(hash)?)))
    else {
        return false;
    };
    Hmac::<sha1::Sha1>::new_from_slice(&salt)
        .is_ok_and(|mac| mac.chain_update(name).verify_slice(&hash).is_ok())
}

/// `content` with `name` removed from every line, dropping lines left without
/// a host name. `@revoked` and `@cert-authority` lines are never touched. Every returned line ends in a newline; an empty result is
/// empty.
fn without_host(content: &str, name: &str) -> String {
    content
        .lines()
        .filter_map(|line| {
            let trimmed = line.trim_start();
            if trimmed.starts_with('#') {
                return Some(line.to_string());
            }
            let Some((hosts, rest)) = trimmed.split_once(char::is_whitespace) else {
                return Some(line.to_string());
            };
            if hosts.starts_with('@') || !hosts.split(',').any(|h| names_host(h, name)) {
                return Some(line.to_string());
            }
            let others: Vec<&str> = hosts.split(',').filter(|h| !names_host(h, name)).collect();
            (!others.is_empty()).then(|| format!("{} {rest}", others.join(",")))
        })
        .map(|line| line + "\n")
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PUB: &str =
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAUf75dRGcmgp9IsLlQkPR7OE7H9zmWgkNmFnFItckpb";

    const RSA: &str = "ssh-rsa AAAAB3NzaC1yc2EAAAADAQABAAABAQCrFwnKfj8VL0eNxs3CaBPm0VctY+AeE2cpeIYQdcjBF6gxeCr/M3lyA1MbsDI/yPkOdBTBl3JpGcMTNPiJAgGjtgZc8YrmFApgAGMM+FLW+xaY0IdnjFoDb1emFcScVZPp+uhmtcbcK7lY9Hq2L80I7H1jMl3qcZoKVkS3k7tAWVp9vtVQmADhdySBm2qBoaGVTr6MCFlVamBG6bN+gOWcRn/9yr2PHZCrTMv5DVcxMpEzQirsrx7vtkA2WvkHKdxpW+CCbhDTlgBkJ7hb1QTwn/TEz8pX1/ax3PsFhxeU2K7xeCS3lqL9ohnVQPh0EWyyfzepOHTGUlCEkVT5ykL5";

    fn known_hosts_file(content: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("labonair-kh-{}", uuid::Uuid::new_v4()));
        std::fs::write(&path, content).unwrap();
        path
    }

    #[test]
    fn another_algorithm_than_the_recorded_one_is_a_mismatch() {
        let ed = russh::keys::PublicKey::from_openssh(PUB).unwrap();
        let rsa = russh::keys::PublicKey::from_openssh(RSA).unwrap();
        let path = known_hosts_file(&format!("h {PUB}\n[h]:2222 {PUB}\n"));
        for port in [22, 2222] {
            assert_eq!(
                check_known_host(&path, "h", port, &ed),
                Ok(KnownHostStatus::Match)
            );
            assert_eq!(
                check_known_host(&path, "h", port, &rsa),
                Ok(KnownHostStatus::Mismatch)
            );
        }
        assert_eq!(
            check_known_host(&path, "other", 22, &rsa),
            Ok(KnownHostStatus::NotFound)
        );
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn replacing_swaps_the_key_in_one_rewrite_and_keeps_other_hosts() {
        let ed = russh::keys::PublicKey::from_openssh(PUB).unwrap();
        let rsa = russh::keys::PublicKey::from_openssh(RSA).unwrap();
        let path = known_hosts_file(&format!("# note\nh,alias {PUB}\n[h]:2222 {PUB}\n"));
        replace_known_host(&path, "h", 22, &rsa).unwrap();
        assert_eq!(
            check_known_host(&path, "h", 22, &rsa),
            Ok(KnownHostStatus::Match)
        );
        assert_eq!(
            check_known_host(&path, "alias", 22, &ed),
            Ok(KnownHostStatus::Match)
        );
        assert_eq!(
            check_known_host(&path, "h", 2222, &ed),
            Ok(KnownHostStatus::Match)
        );
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn replacing_the_only_entry_leaves_no_blank_line() {
        let rsa = russh::keys::PublicKey::from_openssh(RSA).unwrap();
        let path = known_hosts_file(&format!("h {PUB}\n"));
        replace_known_host(&path, "h", 22, &rsa).unwrap();
        let content = std::fs::read_to_string(&path).unwrap();
        assert!(content.starts_with("h ssh-rsa ") && content.matches('\n').count() == 1);
        assert_eq!(without_host(&format!("h {PUB}\n"), "h"), "");
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn unreadable_or_corrupt_known_hosts_fails_closed() {
        let key = russh::keys::PublicKey::from_openssh(PUB).unwrap();
        assert!(check_known_host(&std::env::temp_dir(), "h", 22, &key).is_err());
        let corrupt = known_hosts_file("h ssh-ed25519 !!!notbase64\n");
        assert!(check_known_host(&corrupt, "h", 22, &key).is_err());
        std::fs::remove_file(&corrupt).unwrap();
        assert_eq!(
            check_known_host(&corrupt, "h", 22, &key),
            Ok(KnownHostStatus::NotFound)
        );
    }

    #[test]
    fn replacing_a_port_specific_key_keeps_the_port_22_entry() {
        let rsa = russh::keys::PublicKey::from_openssh(RSA).unwrap();
        let path = known_hosts_file(&format!("h {PUB}\n[h]:2222,alias {PUB}\n"));
        replace_known_host(&path, "h", 2222, &rsa).unwrap();
        let content = std::fs::read_to_string(&path).unwrap();
        assert!(content.starts_with(&format!("h {PUB}\nalias {PUB}\n")));
        assert_eq!(
            check_known_host(&path, "h", 2222, &rsa),
            Ok(KnownHostStatus::Match)
        );
        std::fs::remove_file(path).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn failed_known_hosts_rewrite_is_an_error_and_keeps_the_file() {
        use std::os::unix::fs::PermissionsExt;
        let rsa = russh::keys::PublicKey::from_openssh(RSA).unwrap();
        let dir = std::env::temp_dir().join(format!("labonair-kh-dir-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("known_hosts");
        let original = format!("h {PUB}\n[h]:2222 {PUB}\n");
        std::fs::write(&path, &original).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).unwrap();
        let result = replace_known_host(&path, "h", 2222, &rsa);
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        let content = std::fs::read_to_string(&path).unwrap();
        let leftovers = std::fs::read_dir(&dir).unwrap().count();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(result.is_err());
        assert_eq!(content, original);
        assert_eq!(leftovers, 1);
    }

    const HASHED_H: &str = "|1|AAECAwQFBgcICQoLDA0ODxAREhM=|P52femGmyhHsNXzeKdYpm86Fs/c=";
    const HASHED_H_2222: &str = "|1|AAECAwQFBgcICQoLDA0ODxAREhM=|Avm5UpIGgve3xVXVINJ50c+pB5g=";

    #[test]
    fn replacing_drops_the_hashed_entry_of_that_host_only() {
        let ed = russh::keys::PublicKey::from_openssh(PUB).unwrap();
        let rsa = russh::keys::PublicKey::from_openssh(RSA).unwrap();
        let path = known_hosts_file(&format!("{HASHED_H} {PUB}\n{HASHED_H_2222} {PUB}\n"));
        replace_known_host(&path, "h", 22, &rsa).unwrap();
        let content = std::fs::read_to_string(&path).unwrap();
        assert!(!content.contains(&format!("{HASHED_H} ")));
        assert!(content.contains(&format!("{HASHED_H_2222} {PUB}\n")));
        assert_eq!(
            check_known_host(&path, "h", 22, &rsa),
            Ok(KnownHostStatus::Match)
        );
        assert_eq!(
            check_known_host(&path, "h", 2222, &ed),
            Ok(KnownHostStatus::Match)
        );
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn hashed_pattern_beside_a_plain_one_loses_only_the_matching_name() {
        let line = format!("{HASHED_H},alias {PUB}\n");
        assert_eq!(without_host(&line, "h"), format!("alias {PUB}\n"));
        assert_eq!(without_host(&line, "other"), line);
    }

    #[test]
    fn marker_lines_are_kept_when_the_host_is_replaced() {
        let content = format!(
            "@revoked h {PUB}\n@cert-authority h {PUB}\n@revoked {HASHED_H} {PUB}\nh {PUB}\n"
        );
        assert_eq!(
            without_host(&content, "h"),
            format!("@revoked h {PUB}\n@cert-authority h {PUB}\n@revoked {HASHED_H} {PUB}\n")
        );
    }
}
