# ADR 0020: Release distribution

## Status

Accepted

## Context

The project has no Apple Developer membership, so it cannot notarize builds.
Users still need a downloadable app, and the in-app updater needs artifacts it
can trust.

## Decision

1. Packaged releases target macOS on Apple Silicon only.
2. Release bundles are ad-hoc signed without entitlements. Users clear the quarantine flag themselves, as documented in the README, or install through the Homebrew cask, whose `postflight` does the same and re-signs the app locally.
3. Update trust comes only from the minisign signature checked against `UPDATE_PUBLIC_KEY`, never from the Apple signature. The release workflow fails if an update artifact does not verify against that key.
4. A version tag produces a draft release. A maintainer publishes it after trying the artifacts.
5. Publishing the release updates the cask in `Snenjih/homebrew-labonair` from `packaging/homebrew/labonair.rb.in`.

## Consequences

- First launch needs a manual Terminal command.
- Whoever holds the updater secret key can ship code to users; it lives only in the maintainer's storage and the repository's Actions secrets.
