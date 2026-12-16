#!/bin/sh
# Install hal from a signed release manifest into ~/.local/bin.
#   HAL_UPDATE_URL  the release manifest (latest.json) to install from, e.g.
#                   your org's mirror. Required: HAL has no built-in server.
#   HAL_PUBKEY=RW…  the release signer's minisign public key; makes this
#                   verify the signature too (otherwise only the sha256).
# Building from source works without any of this: cargo install --path crates/hal-cli
set -eu
URL="${HAL_UPDATE_URL:?set HAL_UPDATE_URL to a release manifest (latest.json), or build from source}"
ARCH="$(uname -m)"; OS="$(uname -s | tr '[:upper:]' '[:lower:]')"
case "$ARCH" in arm64) ARCH=aarch64 ;; esac
case "$OS" in darwin) OS=macos ;; esac
TARGET="$ARCH-$OS"
TMP="$(mktemp -d)"; trap 'rm -rf "$TMP"' EXIT
curl -fsSL "$URL" -o "$TMP/latest.json"
field() { python3 -c "import json,sys; print(json.load(open('$TMP/latest.json'))['targets']['$TARGET']['$1'], end='')"; }
BIN_URL="$(field url)" || { echo "no build for $TARGET" >&2; exit 1; }
curl -fsSL "$BIN_URL" -o "$TMP/hal"
WANT="$(field sha256)"
GOT="$( (sha256sum "$TMP/hal" 2>/dev/null || shasum -a 256 "$TMP/hal") | cut -d' ' -f1)"
[ "$WANT" = "$GOT" ] || { echo "sha256 mismatch: refusing to install" >&2; exit 1; }
if [ -n "${HAL_PUBKEY:-}" ]; then
  command -v minisign >/dev/null || { echo "install minisign to verify the signature" >&2; exit 1; }
  field minisig > "$TMP/hal.minisig"
  minisign -Vm "$TMP/hal" -x "$TMP/hal.minisig" -P "$HAL_PUBKEY" >/dev/null || { echo "signature check failed" >&2; exit 1; }
fi
mkdir -p "$HOME/.local/bin"
install -m 0755 "$TMP/hal" "$HOME/.local/bin/hal"
echo "installed $("$HOME/.local/bin/hal" --version 2>/dev/null || echo hal) to ~/.local/bin/hal"
