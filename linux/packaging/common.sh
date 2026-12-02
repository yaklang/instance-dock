#!/usr/bin/env bash
# Shared helpers for the Linux packaging scripts.
set -euo pipefail

PACKAGING_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$PACKAGING_DIR/../.." && pwd)"
VERSION="$(tr -d '[:space:]' <"$ROOT/VERSION")"
OUT_DIR="${YTRAY_DIST_DIR:-$ROOT/linux/dist}"

case "$(uname -m)" in
  x86_64)
    DEB_ARCH=amd64
    RPM_ARCH=x86_64
    APPIMAGE_ARCH=x86_64
    ;;
  aarch64 | arm64)
    DEB_ARCH=arm64
    RPM_ARCH=aarch64
    APPIMAGE_ARCH=aarch64
    ;;
  *)
    echo "unsupported architecture: $(uname -m)" >&2
    exit 1
    ;;
esac

TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/linux/target}"
if [[ "$TARGET_DIR" != /* ]]; then
  TARGET_DIR="$PWD/$TARGET_DIR"
fi
BIN="$TARGET_DIR/release/ytray"

build_binary() {
  if [[ "${YTRAY_SKIP_BUILD:-0}" == "1" ]]; then
    echo "skip build (YTRAY_SKIP_BUILD=1)"
  else
    echo "building ytray $VERSION (release)"
    cargo build --release --manifest-path "$ROOT/linux/Cargo.toml"
  fi
  if [[ ! -x "$BIN" ]]; then
    echo "missing binary: $BIN" >&2
    exit 1
  fi
  echo "binary: $BIN"
}

stage_common() {
  local stage="$1"
  install -Dm755 "$BIN" "$stage/usr/bin/ytray"
  install -Dm644 "$PACKAGING_DIR/io.yaklang.ytray.desktop" \
    "$stage/usr/share/applications/io.yaklang.ytray.desktop"
  install -Dm644 "$PACKAGING_DIR/io.yaklang.ytray.metainfo.xml" \
    "$stage/usr/share/metainfo/io.yaklang.ytray.metainfo.xml"
  install -Dm644 "$PACKAGING_DIR/icons/io.yaklang.ytray-256.png" \
    "$stage/usr/share/icons/hicolor/256x256/apps/io.yaklang.ytray.png"
  install -Dm644 "$PACKAGING_DIR/icons/io.yaklang.ytray-512.png" \
    "$stage/usr/share/icons/hicolor/512x512/apps/io.yaklang.ytray.png"
}

mkdir -p "$OUT_DIR"
