#!/usr/bin/env bash
# Signs the update tarball built by scripts/package-macos.sh and writes the
# signature into latest.json. This is the only script that reads the updater
# key; it runs in the Ubuntu `release` job, apart from the build, and builds nothing.
#
# Usage: scripts/sign-update.sh <bundle-dir>
#
# Environment:
#   LABONAIR_UPDATER_KEY           path to the minisign secret key (required)
#   LABONAIR_UPDATER_KEY_PASSWORD  its password (empty for none)
set -euo pipefail

dir="${1:?usage: scripts/sign-update.sh <bundle-dir>}"
: "${LABONAIR_UPDATER_KEY:?LABONAIR_UPDATER_KEY is not set}"
command -v minisign >/dev/null || { echo "minisign not on PATH" >&2; exit 1; }

version="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["version"])' "$dir/latest.json")"
shopt -s nullglob
tarballs=("$dir"/*.app.tar.gz)
[[ ${#tarballs[@]} -eq 1 ]] || { echo "expected one .app.tar.gz in $dir, found ${#tarballs[@]}" >&2; exit 1; }
tarball="${tarballs[0]}"

# The trusted comment is covered by the signature; the updater requires it to
# equal "Labonair <manifest version>" (crates/updater, signed_version_comment).
printf '%s\n' "${LABONAIR_UPDATER_KEY_PASSWORD:-}" |
	minisign -S -s "$LABONAIR_UPDATER_KEY" -m "$tarball" \
		-t "Labonair $version" -c "Labonair $version update" >/dev/null

python3 - "$dir/latest.json" "$tarball.minisig" <<'PY'
import base64, json, sys
manifest_path, sig_path = sys.argv[1:3]
manifest = json.load(open(manifest_path))
signature = base64.b64encode(open(sig_path, "rb").read()).decode()
for platform in manifest["platforms"].values():
    platform["signature"] = signature
json.dump(manifest, open(manifest_path, "w"), indent=2)
PY
echo "==> signed $tarball ($version)"
