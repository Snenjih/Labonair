#!/usr/bin/env bash
#
# Run the native app from source. `cargo run -p labonair` builds only the app,
# but the app needs the `labonair-host` session server next to its executable
# (ADR 0007), so build both first.
#
# Usage: scripts/dev.sh [--release] [-- app args...]
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."

export CARGO_INCREMENTAL=0

PROFILE_ARGS=()
if [[ "${1:-}" == "--release" ]]; then
	PROFILE_ARGS=(--release)
	shift
fi
[[ "${1:-}" == "--" ]] && shift

cargo build ${PROFILE_ARGS[@]+"${PROFILE_ARGS[@]}"} -p labonair-terminal-host -p labonair-cli
exec cargo run ${PROFILE_ARGS[@]+"${PROFILE_ARGS[@]}"} -p labonair -- "$@"
