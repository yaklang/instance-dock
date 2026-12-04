#!/usr/bin/env bash
# Build an AppImage: linux/dist/YTray-<version>-<arch>.AppImage
#
# The AppImage bundles only YTray. X11/Wayland client libraries and the session's
# desktop portal must already be installed on the target system.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/common.sh"

build_binary

APPDIR="$OUT_DIR/appimage/YTray.AppDir"
rm -rf "$APPDIR"
mkdir -p "$APPDIR/usr/bin" "$APPDIR/usr/share/applications"
install -m755 "$BIN" "$APPDIR/usr/bin/ytray"
install -m644 "$PACKAGING_DIR/io.yaklang.ytray.desktop" "$APPDIR/io.yaklang.ytray.desktop"
install -m644 "$PACKAGING_DIR/io.yaklang.ytray.desktop" "$APPDIR/usr/share/applications/io.yaklang.ytray.desktop"
install -m644 "$PACKAGING_DIR/icons/io.yaklang.ytray-256.png" "$APPDIR/io.yaklang.ytray.png"
mkdir -p "$APPDIR/usr/share/icons/hicolor/256x256/apps"
install -m644 "$PACKAGING_DIR/icons/io.yaklang.ytray-256.png" \
  "$APPDIR/usr/share/icons/hicolor/256x256/apps/io.yaklang.ytray.png"
stage_bundled_extension "$APPDIR"
ln -sf io.yaklang.ytray.png "$APPDIR/.DirIcon"

cat >"$APPDIR/AppRun" <<'EOF'
#!/bin/sh
HERE="$(dirname "$(readlink -f "$0")")"
exec "$HERE/usr/bin/ytray" "$@"
EOF
chmod 755 "$APPDIR/AppRun"

TOOL="${APPIMAGETOOL:-$(command -v appimagetool || true)}"
if [[ -z "$TOOL" ]]; then
  echo "appimagetool not found; set APPIMAGETOOL=/path/to/appimagetool" >&2
  echo "download: https://github.com/AppImage/appimagetool/releases" >&2
  exit 1
fi

APPIMAGE="$OUT_DIR/YTray-${VERSION}-${APPIMAGE_ARCH}.AppImage"
ARCH="$APPIMAGE_ARCH" "$TOOL" --appimage-extract-and-run "$APPDIR" "$APPIMAGE"
echo "package: $APPIMAGE"
