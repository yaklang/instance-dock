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
EXTENSION_BUNDLE=""

prepare_extension_bundle() {
  if [[ -n "${YTRAY_EXTENSION_BUNDLE_DIRECTORY:-}" ]]; then
    EXTENSION_BUNDLE="$YTRAY_EXTENSION_BUNDLE_DIRECTORY"
  else
    local output="$OUT_DIR/bundled-extension"
    if [[ -f "$output/bundled-extension.json" && -f "$output/yakit-browser-agent.zip" ]]; then
      EXTENSION_BUNDLE="$output"
    elif [[ "${YTRAY_SKIP_EXTENSION_BUNDLE:-0}" == "1" ]]; then
      echo "warning: building without the bundled Yakit Browser Agent" >&2
      return 0
    else
      echo "building bundled Yakit Browser Agent"
      node "$ROOT/script/prepare-yakit-browser-agent.mjs" "$output"
      EXTENSION_BUNDLE="$output"
    fi
  fi
  if [[ ! -f "$EXTENSION_BUNDLE/bundled-extension.json" || ! -f "$EXTENSION_BUNDLE/yakit-browser-agent.zip" ]]; then
    echo "missing bundled extension in $EXTENSION_BUNDLE" >&2
    exit 1
  fi
}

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
  prepare_extension_bundle
}

stage_bundled_extension() {
  local stage="$1"
  if [[ -z "$EXTENSION_BUNDLE" ]]; then
    return 0
  fi
  install -Dm644 "$EXTENSION_BUNDLE/yakit-browser-agent.zip" \
    "$stage/usr/share/ytray/BundledExtension/yakit-browser-agent.zip"
  install -Dm644 "$EXTENSION_BUNDLE/bundled-extension.json" \
    "$stage/usr/share/ytray/BundledExtension/bundled-extension.json"
}

stage_common() {
  local stage="$1"
  install -Dm755 "$BIN" "$stage/usr/bin/ytray"
  stage_bundled_extension "$stage"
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
