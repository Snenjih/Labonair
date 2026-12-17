// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Attention signals beside OS notifications: alert sounds and the Dock icon
//! badge. GPUI-free. Only macOS has adapters; elsewhere both log
//! once and do nothing. Call from the main thread; neither call blocks.

use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex, PoisonError,
    },
};

/// Which alert sound to play.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlertSound {
    Attention,
    Success,
}

/// Play a system alert sound at `volume` (0.0..=1.0).
pub fn play_alert_sound(sound: AlertSound, volume: f32) {
    if volume > 0.0 {
        platform::play(sound, volume.min(1.0));
    }
}

static COUNTS: Mutex<BTreeMap<u64, usize>> = Mutex::new(BTreeMap::new());

/// One owner's share of the Dock icon badge. The badge shows the sum of all
/// live shares and disappears at zero; dropping a share withdraws it.
pub struct DockBadge(u64);

impl DockBadge {
    pub fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }

    pub fn set(&mut self, count: usize) {
        if let Some(total) = update(self.0, count) {
            platform::set_badge(total);
        }
    }
}

impl Default for DockBadge {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for DockBadge {
    fn drop(&mut self) {
        self.set(0);
    }
}

/// Store one share; returns the new total only when it changed.
fn update(owner: u64, count: usize) -> Option<usize> {
    let mut counts = COUNTS.lock().unwrap_or_else(PoisonError::into_inner);
    let before: usize = counts.values().sum();
    if count == 0 {
        counts.remove(&owner);
    } else {
        counts.insert(owner, count);
    }
    let after = counts.values().sum();
    (before != after).then_some(after)
}

#[cfg(target_os = "macos")]
mod platform {
    use super::AlertSound;
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSSound};
    use objc2_foundation::NSString;

    pub(super) fn play(sound: AlertSound, volume: f32) {
        let name = NSString::from_str(match sound {
            AlertSound::Attention => "Ping",
            AlertSound::Success => "Glass",
        });
        let Some(sound) = NSSound::soundNamed(&name) else {
            tracing::warn!(%name, "agent alert sound is not available");
            return;
        };
        sound.setVolume(volume);
        // Playback is asynchronous; `false` means it is already playing.
        sound.play();
    }

    pub(super) fn set_badge(count: usize) {
        let Some(mtm) = MainThreadMarker::new() else {
            tracing::warn!("Dock badge update skipped: not on the main thread");
            return;
        };
        let label = (count > 0).then(|| NSString::from_str(&count.to_string()));
        NSApplication::sharedApplication(mtm)
            .dockTile()
            .setBadgeLabel(label.as_deref());
    }
}

#[cfg(not(target_os = "macos"))]
mod platform {
    use super::AlertSound;
    use std::sync::Once;

    pub(super) fn play(_: AlertSound, _: f32) {
        static LOG: Once = Once::new();
        LOG.call_once(|| eprintln!("alert sounds are only supported on macOS; ignoring"));
    }

    pub(super) fn set_badge(_: usize) {
        static LOG: Once = Once::new();
        LOG.call_once(|| eprintln!("the Dock badge is only supported on macOS; ignoring"));
    }
}

#[cfg(test)]
mod tests {
    use super::update;

    #[test]
    fn badge_total_sums_owners_and_reports_only_changes() {
        // Owner ids far above any `DockBadge::new` in this process.
        let (a, b) = (u64::MAX, u64::MAX - 1);
        assert_eq!(update(a, 2), Some(2));
        assert_eq!(update(b, 1), Some(3));
        assert_eq!(update(b, 1), None);
        assert_eq!(update(a, 0), Some(1));
        assert_eq!(update(b, 0), Some(0));
    }
}
