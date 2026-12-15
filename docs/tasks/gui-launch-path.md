# gui-launch-path - Find language servers when launched from the GUI
Status: open
Owner crate: labonair-editor (ADR 0015)
## Goal
An app started from Finder or the Dock has a minimal `PATH`, so servers installed through Homebrew, npm or mise are not found. They should be found as they are from a terminal launch, still only in absolute entries outside the project.
## Open acceptance items
- [ ] The search path includes the user's login-shell `PATH`, resolved off the UI thread.
- [ ] ADR 0015 item 3 and its consequences describe the chosen source.
## Verification gates
scripts/check.sh and git diff --check, plus a Dock launch of the packaged app
