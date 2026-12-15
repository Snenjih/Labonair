# release-gate - Gate the release build and isolate the signing key
Status: open
Owner crate: none (`.github/workflows/release.yml`, `scripts/package-macos.sh`)
## Goal
A signed release is only built from a tree that passed `scripts/check.sh`, and code run during the build cannot read the signing key. Postponed by the owner; release changes need approval first.
## Open acceptance items
- [ ] The release workflow runs `scripts/check.sh` before packaging.
- [ ] The updater signing key and its password are only present in a signing step that runs no build code (build scripts, proc macros, installed tools).
## Verification gates
scripts/check.sh and git diff --check, plus a dry run of the workflow
