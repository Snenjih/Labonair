// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Download, verify and apply an update.
//!
//! Download, verify and install of a release, driven by the `latest.json`
//! manifest:
//!
//! * [`fetch_manifest`]: GET the `latest.json` manifest.
//! * [`download_update`]: stream the artifact with progress callbacks.
//! * [`verify_update`]: minisign (Ed25519, pre-hashed) signature check.
//! * [`apply_macos_update`]: atomically swap the `.app` bundle.
//! * [`relaunch_after_exit`]: re-open the freshly installed bundle after exit.
//!
//! The whole "download → verify → apply" chain refuses to touch anything on a
//! bad or missing signature.

use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::Engine as _;
use labonair_util::time::now_secs;
use minisign_verify::{PublicKey, Signature};

use super::UpdateManifest;

/// Minisign public key the release artifacts are signed with (the single-line
/// base64 form — the second line of a `minisign.pub` file).
///
/// The matching secret key lives only in the release CI secrets
/// (`LABONAIR_UPDATER_PRIVATE_KEY` / `LABONAIR_UPDATER_KEY_PASSWORD`). Rotating
/// the key (`minisign -G`) means shipping a new build with the new public key
/// *before* signing releases with the new secret — older installs reject them.
pub const UPDATE_PUBLIC_KEY: &str = "RWRTBqt0AsF0P1AXPF5DbESvUiK9hFOVwQYLmH1LBi6YNVImS0YTrPcu";

/// Auto-check cadence (6 hours).
pub const CHECK_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);

/// Progress of an in-flight download.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DownloadProgress {
    pub downloaded: u64,
    /// `None` when the server sends no `Content-Length`.
    pub total: Option<u64>,
}

/// Fetch and parse the `latest.json` update manifest.
pub async fn fetch_manifest(endpoint: &str) -> Result<UpdateManifest, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|e| e.to_string())?;
    let res = client
        .get(endpoint)
        .send()
        .await
        .map_err(|e| format!("update check failed: {e}"))?;
    let status = res.status();
    let body = res.text().await.map_err(|e| e.to_string())?;
    manifest_from_response(status.as_u16(), &body)
}

/// Map the manifest HTTP response. A 404 means no release is published yet,
/// which is "no update available", not an error.
fn manifest_from_response(status: u16, body: &str) -> Result<UpdateManifest, String> {
    match status {
        404 => Ok(UpdateManifest {
            version: super::CURRENT_VERSION.to_string(),
            notes: None,
            pub_date: None,
            platforms: Default::default(),
        }),
        200..=299 => UpdateManifest::parse(body),
        _ => Err(format!("update check failed: HTTP {status}")),
    }
}

/// Download `url` into memory, invoking `on_progress` after every chunk.
pub async fn download_update(
    url: &str,
    mut on_progress: impl FnMut(DownloadProgress),
) -> Result<Vec<u8>, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(300))
        .build()
        .map_err(|e| e.to_string())?;
    let mut res = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("download failed: {e}"))?;
    if !res.status().is_success() {
        return Err(format!("download failed: HTTP {}", res.status()));
    }
    let total = res.content_length();
    let mut buf = Vec::with_capacity(total.unwrap_or(0) as usize);
    on_progress(DownloadProgress {
        downloaded: 0,
        total,
    });
    while let Some(chunk) = res.chunk().await.map_err(|e| e.to_string())? {
        buf.extend_from_slice(&chunk);
        on_progress(DownloadProgress {
            downloaded: buf.len() as u64,
            total,
        });
    }
    Ok(buf)
}

/// Verify a downloaded artifact against a minisign signature.
///
/// `signature_b64` is the base64 of the whole `.minisig`/`.sig` file content
/// (the shape stored in `latest.json`). `public_key_b64` defaults to
/// [`UPDATE_PUBLIC_KEY`]. An empty key or empty signature is a hard error: the
/// update is never applied unverified.
///
/// The signed trusted comment must be [`signed_version_comment`] of
/// `version`, so a validly signed older artifact cannot be offered as a newer
/// release.
pub fn verify_update(
    artifact: &[u8],
    signature_b64: &str,
    public_key_b64: &str,
    version: &str,
) -> Result<(), String> {
    if public_key_b64.trim().is_empty() {
        return Err("no updater public key configured — refusing unverified update".into());
    }
    if signature_b64.trim().is_empty() {
        return Err("update artifact has no signature — refusing to install".into());
    }
    let pk = PublicKey::from_base64(public_key_b64.trim())
        .map_err(|e| format!("invalid updater public key: {e}"))?;
    let sig_file = base64::engine::general_purpose::STANDARD
        .decode(signature_b64.trim())
        .map_err(|e| format!("invalid signature encoding: {e}"))?;
    let sig_file =
        String::from_utf8(sig_file).map_err(|_| "signature is not valid UTF-8".to_string())?;
    let sig = Signature::decode(&sig_file).map_err(|e| format!("malformed signature: {e}"))?;
    pk.verify(artifact, &sig, false)
        .map_err(|e| format!("signature verification failed: {e}"))?;
    let expected = signed_version_comment(version);
    if sig.trusted_comment() != expected {
        return Err(format!(
            "signature covers \"{}\", not \"{expected}\" — refusing to install",
            sig.trusted_comment()
        ));
    }
    Ok(())
}

/// The trusted comment `scripts/package-macos.sh` signs for a release.
pub fn signed_version_comment(version: &str) -> String {
    format!("Labonair {}", version.trim().trim_start_matches('v'))
}

/// The `.app` bundle the running binary lives in
/// (`…/Labonair.app/Contents/MacOS/labonair` → `…/Labonair.app`).
pub fn current_app_bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    exe.ancestors()
        .find(|p| p.extension().map(|e| e == "app").unwrap_or(false))
        .map(Path::to_path_buf)
}

/// Unpack a downloaded macOS update (`<name>.app.tar.gz`) and atomically swap it
/// over `current_bundle`.
///
/// Layout expected inside the archive: a single top-level `*.app` directory.
/// The running bundle is moved aside to `…/<name>.app.old-<ts>` first, then the
/// fresh bundle is renamed into place and the old copy removed. A failure to
/// write next to `current_bundle` (e.g. `/Applications` without permission)
/// surfaces as a descriptive error for the notification layer.
pub fn apply_macos_update(archive: &[u8], current_bundle: &Path) -> Result<(), String> {
    let parent = current_bundle
        .parent()
        .ok_or("cannot resolve install directory")?;
    let stage = parent.join(format!(".labonair-update-{}", now_secs() as u64));
    std::fs::create_dir_all(&stage).map_err(|e| format!("cannot stage update: {e}"))?;

    let cleanup = |dir: &Path| {
        let _ = std::fs::remove_dir_all(dir);
    };

    let decoder = flate2::read::GzDecoder::new(archive);
    let mut tar = tar::Archive::new(decoder);
    if let Err(e) = tar.unpack(&stage) {
        cleanup(&stage);
        return Err(format!("cannot unpack update: {e}"));
    }

    let new_bundle = match find_app_bundle(&stage) {
        Some(p) => p,
        None => {
            cleanup(&stage);
            return Err("update archive contains no .app bundle".into());
        }
    };

    let backup = parent.join(format!(
        "{}.old-{}",
        current_bundle
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("Labonair.app"),
        now_secs() as u64
    ));

    if let Err(e) = std::fs::rename(current_bundle, &backup) {
        cleanup(&stage);
        return Err(format!("cannot replace the current app (permission?): {e}"));
    }
    if let Err(e) = std::fs::rename(&new_bundle, current_bundle) {
        // Roll back so the app stays runnable.
        let _ = std::fs::rename(&backup, current_bundle);
        cleanup(&stage);
        return Err(format!("cannot move the new app into place: {e}"));
    }
    let _ = std::fs::remove_dir_all(&backup);
    cleanup(&stage);
    Ok(())
}

/// Open `bundle` once the current process is gone. The caller still has to quit
/// the app; `open` would only activate an instance that is still running.
pub fn relaunch_after_exit(bundle: &Path) -> std::io::Result<()> {
    std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg("while kill -0 \"$0\" 2>/dev/null; do sleep 0.2; done; exec /usr/bin/open \"$1\"")
        .arg(std::process::id().to_string())
        .arg(bundle)
        .spawn()
        .map(drop)
}

fn find_app_bundle(dir: &Path) -> Option<PathBuf> {
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for entry in std::fs::read_dir(&d).ok()?.flatten() {
            let path = entry.path();
            if path.is_dir() {
                if path.extension().map(|e| e == "app").unwrap_or(false) {
                    return Some(path);
                }
                stack.push(path);
            }
        }
    }
    None
}

// ── Auto-check timestamp ─────────────────────────────────────────────────────

fn last_check_path(dir: &Path) -> PathBuf {
    dir.join("updater-last-check")
}

/// Record "an update check ran now" so [`should_auto_check`] backs off.
pub fn record_check_now() {
    record_check_now_in(&labonair_filesystem::paths::config_dir());
}

/// Should the app run a background update check? `true` when there is no record
/// or the last one is older than [`CHECK_INTERVAL`].
pub fn should_auto_check() -> bool {
    should_auto_check_in(&labonair_filesystem::paths::config_dir())
}

pub(crate) fn record_check_now_in(dir: &Path) {
    let _ = std::fs::write(last_check_path(dir), (now_secs() as u64).to_string());
}

pub(crate) fn should_auto_check_in(dir: &Path) -> bool {
    let Ok(raw) = std::fs::read_to_string(last_check_path(dir)) else {
        return true;
    };
    let Ok(last) = raw.trim().parse::<u64>() else {
        return true;
    };
    (now_secs() as u64).saturating_sub(last) >= CHECK_INTERVAL.as_secs()
}

#[cfg(test)]
mod tests {
    #[test]
    fn missing_release_is_no_update() {
        let m = super::manifest_from_response(404, "Not Found").unwrap();
        assert!(m.available().is_none());
        assert!(super::manifest_from_response(500, "").is_err());
    }

    use super::*;
    use std::io::Cursor;

    fn tmp() -> PathBuf {
        let d = std::env::temp_dir().join(format!("labonair-upd-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    const VERSION: &str = "1.2.0";

    fn sign(data: &[u8]) -> (String, String) {
        sign_for(data, VERSION)
    }

    fn sign_for(data: &[u8], version: &str) -> (String, String) {
        use minisign::{sign, KeyPair};
        let KeyPair { pk, sk } = KeyPair::generate_unencrypted_keypair().unwrap();
        let comment = signed_version_comment(version);
        let sig_box = sign(Some(&pk), &sk, Cursor::new(data), Some(&comment), None).unwrap();
        let sig_b64 = base64::engine::general_purpose::STANDARD.encode(sig_box.into_string());
        (pk.to_base64(), sig_b64)
    }

    #[test]
    fn valid_signature_passes() {
        let data = b"labonair-update-artifact-bytes";
        let (pk, sig) = sign(data);
        assert!(verify_update(data, &sig, &pk, VERSION).is_ok());
    }

    #[test]
    fn a_signature_for_another_version_is_rejected() {
        let data = b"labonair-update-artifact-bytes";
        let (pk, sig) = sign_for(data, "1.1.0");
        let err = verify_update(data, &sig, &pk, "1.2.0").unwrap_err();
        assert!(err.contains("Labonair 1.1.0"), "{err}");
    }

    #[test]
    fn a_leading_v_in_the_manifest_version_is_ignored() {
        let data = b"labonair-update-artifact-bytes";
        let (pk, sig) = sign(data);
        assert!(verify_update(data, &sig, &pk, "v1.2.0").is_ok());
    }

    #[test]
    fn tampered_artifact_is_rejected() {
        let data = b"labonair-update-artifact-bytes";
        let (pk, sig) = sign(data);
        let mut bad = data.to_vec();
        bad[0] ^= 0xff;
        assert!(verify_update(&bad, &sig, &pk, VERSION).is_err());
    }

    #[test]
    fn wrong_key_is_rejected() {
        let data = b"payload";
        let (_pk, sig) = sign(data);
        let (other_pk, _) = sign(b"unrelated");
        assert!(verify_update(data, &sig, &other_pk, VERSION).is_err());
    }

    #[test]
    fn missing_signature_or_key_is_an_error() {
        assert!(verify_update(b"x", "", "RWQsomekey", VERSION).is_err());
        assert!(verify_update(b"x", "c2ln", "", VERSION).is_err());
    }

    #[test]
    fn baked_in_public_key_parses_and_rejects_foreign_signatures() {
        // Guard: a typo in UPDATE_PUBLIC_KEY would silently disable updates.
        assert!(PublicKey::from_base64(UPDATE_PUBLIC_KEY).is_ok());
        let (_pk, sig) = sign(b"payload");
        let err = verify_update(b"payload", &sig, UPDATE_PUBLIC_KEY, VERSION).unwrap_err();
        assert!(err.contains("verification failed"), "{err}");
    }

    #[test]
    fn auto_check_backoff() {
        let dir = tmp();
        assert!(should_auto_check_in(&dir), "no record → check");
        record_check_now_in(&dir);
        assert!(!should_auto_check_in(&dir), "just checked → back off");
        std::fs::write(
            last_check_path(&dir),
            (now_secs() as u64 - CHECK_INTERVAL.as_secs() - 1).to_string(),
        )
        .unwrap();
        assert!(should_auto_check_in(&dir), "stale record → check");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn apply_swaps_the_bundle() {
        let root = tmp();
        let install = root.join("Applications");
        std::fs::create_dir_all(&install).unwrap();
        let bundle = install.join("Labonair.app");
        std::fs::create_dir_all(bundle.join("Contents/MacOS")).unwrap();
        std::fs::write(bundle.join("Contents/MacOS/labonair"), b"OLD").unwrap();

        // Build a .app.tar.gz with a newer marker.
        let src = root.join("src");
        let new_app = src.join("Labonair.app/Contents/MacOS");
        std::fs::create_dir_all(&new_app).unwrap();
        std::fs::write(new_app.join("labonair"), b"NEW").unwrap();
        let mut ar = tar::Builder::new(flate2::write::GzEncoder::new(
            Vec::new(),
            flate2::Compression::default(),
        ));
        ar.append_dir_all("Labonair.app", src.join("Labonair.app"))
            .unwrap();
        let archive = ar.into_inner().unwrap().finish().unwrap();

        apply_macos_update(&archive, &bundle).unwrap();
        let got = std::fs::read(bundle.join("Contents/MacOS/labonair")).unwrap();
        assert_eq!(got, b"NEW");
        // No stray staging/backup dirs left behind.
        let leftovers: Vec<_> = std::fs::read_dir(&install)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(leftovers, vec!["Labonair.app".to_string()]);
        std::fs::remove_dir_all(&root).ok();
    }
}
