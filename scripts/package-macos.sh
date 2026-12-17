#!/usr/bin/env bash
#
# Build a distributable macOS .app bundle (and optionally a .dmg) for Labonair.
#
# There is no `tauri bundle` equivalent for a GPUI app, so the bundle is
# assembled by hand from a release build of the `labonair` binary + the static
# assets in packaging/macos/. Fonts and Tree-sitter grammars are compiled into
# the binary (see crates/theme/src/fonts.rs and crates/editor/Cargo.toml).
# Human-readable license texts are copied separately into Contents/Resources.
#
# Usage:
#   scripts/package-macos.sh [--dmg] [--target <triple>]
#
# Environment:
#   LABONAIR_SIGN_IDENTITY   codesign identity ("Developer ID Application: …" or
#                            "-" for ad-hoc). Unset → no signing.
#   LABONAIR_NOTARY_PROFILE  `xcrun notarytool` keychain profile name. Set (with
#                            a Developer ID signature) → notarize + staple.
#   LABONAIR_UPDATER_KEY     path to a minisign secret key. Set → sign the
#                            auto-update artifact (needs `minisign` on PATH).
#   LABONAIR_UPDATER_KEY_PASSWORD  password for that key (empty for none).
#
# Auto-update artifacts (always produced): a `<name>.app.tar.gz` tarball of the
# finished bundle and a legacy-compatible `latest.json` manifest next to the
# dmg. The native updater has no Tauri runtime dependency.
# The `signature` field is filled from `<tarball>.minisig` when the key is set,
# and left empty otherwise (the in-app updater then refuses the update — safe).
#
# See docs/release.md for the full release procedure.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"

DMG=0
CARGO_TARGET_ARGS=()
TARGET_TRIPLE=""
while [[ $# -gt 0 ]]; do
	case "$1" in
		--dmg) DMG=1; shift ;;
		--target) TARGET_TRIPLE="$2"; CARGO_TARGET_ARGS=(--target "$2"); shift 2 ;;
		*) echo "unknown argument: $1" >&2; exit 2 ;;
	esac
done

# --- version (single source of truth: workspace Cargo.toml) -------------------
VERSION="$(awk -F'"' '/^\[workspace\.package\]$/{p=1; next} /^\[/{p=0} p && /^[[:space:]]*version[[:space:]]*=/{print $2; exit}' Cargo.toml)"
[[ -n "$VERSION" ]] || { echo "could not read workspace version from Cargo.toml" >&2; exit 1; }
BUILD="$(git rev-list --count HEAD 2>/dev/null || echo 1)"
echo "==> Labonair $VERSION (build $BUILD)"

# --- release build -----------------------------------------------------------
# `labonair-host` is the detached session host daemon (ADR 0006). The app finds
# it next to its own executable, copies it to the data dir and starts that copy.
# `labonair-cli` is the thin command-line executable (ADR 0011); the PATH link
# and the `labonair` command point at it.
echo "==> cargo build --release -p labonair -p labonair-terminal-host -p labonair-cli ${CARGO_TARGET_ARGS[*]:-}"
cargo build --release -p labonair -p labonair-terminal-host -p labonair-cli ${CARGO_TARGET_ARGS[@]+"${CARGO_TARGET_ARGS[@]}"}

if [[ -n "$TARGET_TRIPLE" ]]; then
	BIN="target/$TARGET_TRIPLE/release/labonair"
	HOST_BIN="target/$TARGET_TRIPLE/release/labonair-host"
	CLI_BIN="target/$TARGET_TRIPLE/release/labonair-cli"
else
	BIN="target/release/labonair"
	HOST_BIN="target/release/labonair-host"
	CLI_BIN="target/release/labonair-cli"
fi
[[ -x "$BIN" ]] || { echo "build produced no binary at $BIN" >&2; exit 1; }
[[ -x "$CLI_BIN" ]] || { echo "build produced no binary at $CLI_BIN" >&2; exit 1; }
[[ -x "$HOST_BIN" ]] || { echo "build produced no binary at $HOST_BIN" >&2; exit 1; }

# --- assemble the bundle ----------------------------------------------------
APP="target/release/bundle/macos/Labonair.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"

cp "$BIN" "$APP/Contents/MacOS/labonair"
cp "$HOST_BIN" "$APP/Contents/MacOS/labonair-host"
cp "$CLI_BIN" "$APP/Contents/MacOS/labonair-cli"
# The `labonair` command that local terminals put on PATH (the GUI executable
# in Contents/MacOS has the same name).
mkdir -p "$APP/Contents/Resources/bin"
ln -s ../../MacOS/labonair-cli "$APP/Contents/Resources/bin/labonair"
cp packaging/macos/AppIcon.icns "$APP/Contents/Resources/AppIcon.icns"
cp LICENSE ADDITIONAL-TERMS.md "$APP/Contents/Resources/"

LICENSES_DIR="$APP/Contents/Resources/Licenses"
mkdir -p "$LICENSES_DIR/Fonts" "$LICENSES_DIR/GPUI" "$LICENSES_DIR/Icons/Material"
cp vendor/gpui/LICENSE-APACHE "$LICENSES_DIR/GPUI/LICENSE-APACHE"
cp crates/shell/assets/icons/LICENSES "$LICENSES_DIR/Icons/Lucide-ISC.txt"
cp crates/shell/assets/icons/LICENSE-FEATHER-MIT "$LICENSES_DIR/Icons/Lucide-Feather-MIT.txt"
cp crates/shell/assets/icons/material_icon_theme/LICENSE-APACHE "$LICENSES_DIR/Icons/Material/LICENSE-APACHE"
cp crates/shell/assets/icons/material_icon_theme/LICENSE-MIT "$LICENSES_DIR/Icons/Material/LICENSE-MIT"
cp crates/shell/assets/icons/material_icon_theme/NOTICE.md "$LICENSES_DIR/Icons/Material/NOTICE.md"
cp crates/theme/assets/fonts/LICENSE \
	crates/theme/assets/fonts/IBMPlexSans-license.txt \
	crates/theme/assets/fonts/Inter-OFL.txt \
	crates/theme/assets/fonts/JetBrainsMono-OFL.txt \
	crates/theme/assets/fonts/Lilex-OFL.txt \
	"$LICENSES_DIR/Fonts/"

if ! command -v cargo-about >/dev/null 2>&1; then
	echo "cargo-about 0.9.3 is required to package third-party dependency licenses" >&2
	exit 1
fi
if [[ "$(cargo-about --version)" != "cargo-about 0.9.3" ]]; then
	echo "cargo-about 0.9.3 is required to package third-party dependency licenses" >&2
	exit 1
fi
cargo-about generate --fail --locked --workspace \
	--config packaging/licenses/about.toml \
	-o "$APP/Contents/Resources/THIRD-PARTY-LICENSES.txt" \
	packaging/licenses/third-party-licenses.hbs
sed -e "s/__VERSION__/$VERSION/" -e "s/__BUILD__/$BUILD/" \
	packaging/macos/Info.plist > "$APP/Contents/Info.plist"
printf 'APPL????' > "$APP/Contents/PkgInfo"

plutil -lint "$APP/Contents/Info.plist"
echo "==> bundle assembled: $APP"

# --- optional signing -------------------------------------------------------
if [[ -n "${LABONAIR_SIGN_IDENTITY:-}" ]]; then
	echo "==> codesign ($LABONAIR_SIGN_IDENTITY)"
	if [[ "$LABONAIR_SIGN_IDENTITY" == "-" ]]; then
		# Ad-hoc: no team identity, so macOS would refuse to launch a bundle that
		# claims keychain-access-groups, and there is nothing to timestamp.
		codesign --force --deep --sign - "$APP"
	else
		codesign --force --deep --options runtime --timestamp \
			--entitlements packaging/macos/Labonair.entitlements \
			--sign "$LABONAIR_SIGN_IDENTITY" "$APP"
	fi
	codesign --verify --deep --strict --verbose=2 "$APP"
else
	echo "==> skipping codesign (LABONAIR_SIGN_IDENTITY unset)"
fi

# --- optional dmg ---------------------------------------------------------
DMG_PATH="target/release/bundle/macos/Labonair_${VERSION}_$(uname -m).dmg"
if [[ $DMG -eq 1 ]]; then
	echo "==> building dmg"
	rm -f "$DMG_PATH"
	STAGE="$(mktemp -d)"
	cp -R "$APP" "$STAGE/"
	ln -s /Applications "$STAGE/Applications"
	hdiutil create -volname "Labonair" -srcfolder "$STAGE" -ov -format UDZO "$DMG_PATH"
	rm -rf "$STAGE"
	[[ -n "${LABONAIR_SIGN_IDENTITY:-}" ]] && codesign --force --sign "$LABONAIR_SIGN_IDENTITY" "$DMG_PATH"
	echo "==> dmg: $DMG_PATH"
fi

# --- optional notarization ------------------------------------------------
if [[ -n "${LABONAIR_NOTARY_PROFILE:-}" && -n "${LABONAIR_SIGN_IDENTITY:-}" ]]; then
	TO_NOTARIZE="$APP"
	[[ $DMG -eq 1 ]] && TO_NOTARIZE="$DMG_PATH"
	echo "==> notarize $TO_NOTARIZE"
	if [[ "$TO_NOTARIZE" == *.app ]]; then
		ZIP="target/release/bundle/macos/Labonair_notarize.zip"
		ditto -c -k --keepParent "$APP" "$ZIP"
		xcrun notarytool submit "$ZIP" --keychain-profile "$LABONAIR_NOTARY_PROFILE" --wait
		xcrun stapler staple "$APP"
	else
		xcrun notarytool submit "$TO_NOTARIZE" --keychain-profile "$LABONAIR_NOTARY_PROFILE" --wait
		xcrun stapler staple "$TO_NOTARIZE"
	fi
else
	echo "==> skipping notarization (needs LABONAIR_NOTARY_PROFILE + LABONAIR_SIGN_IDENTITY)"
fi

# --- auto-update artifact + manifest -------------------------------------
ARCH="$(uname -m)"
case "$ARCH" in
	arm64) UPDATE_TARGET="darwin-aarch64" ;;
	x86_64) UPDATE_TARGET="darwin-x86_64" ;;
	*) UPDATE_TARGET="darwin-$ARCH" ;;
esac
OUT_DIR="target/release/bundle/macos"
TARBALL="$OUT_DIR/Labonair_${VERSION}_${ARCH}.app.tar.gz"
echo "==> update tarball: $TARBALL"
tar -C "$OUT_DIR" -czf "$TARBALL" "Labonair.app"

SIGNATURE=""
if [[ -n "${LABONAIR_UPDATER_KEY:-}" ]]; then
	if command -v minisign >/dev/null 2>&1; then
		echo "==> minisign $TARBALL"
		printf '%s\n' "${LABONAIR_UPDATER_KEY_PASSWORD:-}" | \
			minisign -S -s "$LABONAIR_UPDATER_KEY" -m "$TARBALL" \
			-t "Labonair $VERSION" -c "Labonair $VERSION update" >/dev/null
		SIGNATURE="$(base64 < "$TARBALL.minisig" | tr -d '\n')"
	else
		echo "!! LABONAIR_UPDATER_KEY set but 'minisign' not on PATH — artifact left unsigned" >&2
	fi
else
	echo "==> skipping update signing (LABONAIR_UPDATER_KEY unset)"
fi

PUB_DATE="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
NOTES="See https://github.com/Snenjih/Labonair/releases/tag/v${VERSION}"
cat > "$OUT_DIR/latest.json" <<JSON
{
  "version": "${VERSION}",
  "notes": "${NOTES}",
  "pub_date": "${PUB_DATE}",
  "platforms": {
    "${UPDATE_TARGET}": {
      "url": "https://github.com/Snenjih/Labonair/releases/download/v${VERSION}/$(basename "$TARBALL")",
      "signature": "${SIGNATURE}"
    }
  }
}
JSON
echo "==> manifest: $OUT_DIR/latest.json"

echo "==> done: $APP"
