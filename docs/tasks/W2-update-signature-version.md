# W2 - Bind the version to the update signature

Status: open (postponed by the owner)
Owner crate: labonair-updater (capability row in docs/modules.md)

## Goal

An update is installed only if its signature covers the version the manifest announces, so a validly signed older artifact cannot be served as a newer release. Today `verify_update` in `crates/updater/src/install.rs` checks the signature over the artifact bytes alone.

## Open acceptance items

- [ ] Release signing includes the version in the signed data (for minisign: the trusted comment). This changes release signing and needs the owner's approval first.
- [ ] The updater rejects a signature whose version differs from the manifest version, with a test.

## Verification gates

scripts/check.sh and git diff --check (plus focused tests)
