#!/bin/sh
# Install hal from a signed release manifest into ~/.local/bin.
#   HAL_UPDATE_URL  the release manifest (latest.json) to install from, e.g.
#                   your org's mirror. Required: HAL has no built-in server.
#   HAL_PUBKEY=RW…  the release signer's minisign public key; makes this
#                   verify the signature too (otherwise only the sha256).
# Without HAL_UPDATE_URL, run from a checkout of the repo, this builds hal and
# hald from source (needs cargo) and installs them the same way.
set -eu
DEST="$HOME/.local/bin"
path_note() {
  case ":$PATH:" in *":$DEST:"*) ;; *) echo "add $DEST to your PATH, e.g.: export PATH=\"$DEST:\$PATH\"" ;; esac
}
if [ -z "${HAL_UPDATE_URL:-}" ]; then
  SRC="$(cd "$(dirname "$0")" && pwd)"
  if [ ! -f "$SRC/Cargo.toml" ] || [ ! -d "$SRC/crates/hal-cli" ]; then
    echo "set HAL_UPDATE_URL to a release manifest (latest.json), or run this from a checkout of the HAL repo to build from source" >&2
    exit 1
  fi
  command -v cargo >/dev/null || { echo "building from source needs Rust (cargo): https://rustup.rs" >&2; exit 1; }
  echo "building hal and hald from source in $SRC (release; the first build takes a few minutes)…"
  (cd "$SRC" && cargo build --release --locked --bin hal --bin hald)
  mkdir -p "$DEST"
  install -m 0755 "$SRC/target/release/hal" "$DEST/hal"
  install -m 0755 "$SRC/target/release/hald" "$DEST/hald"
  echo "installed $("$DEST/hal" --version 2>/dev/null || echo hal) and hald to $DEST"
  path_note
  exit 0
fi
URL="$HAL_UPDATE_URL"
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
mkdir -p "$DEST"
install -m 0755 "$TMP/hal" "$DEST/hal"
echo "installed $("$DEST/hal" --version 2>/dev/null || echo hal) to $DEST/hal"
path_note
