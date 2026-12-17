#!/usr/bin/env bash
# Canonical local/CI gate: fmt, check, clippy, test, crate-graph rules, repo guards,
# unused dependencies.
set -euo pipefail
cd "$(dirname "$0")/.."
python3 -I scripts/gen-tab-icons.py --check
cargo fmt --check
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
# Install: cargo install cargo-machete --version 0.9.2 --locked
cargo machete
scripts/check-crate-deps.sh
python3 -I scripts/changelog.py --self-test
python3 -I scripts/lint-repo.py --self-test
python3 -I scripts/lint-repo.py
