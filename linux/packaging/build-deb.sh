#!/usr/bin/env bash
# Build a Debian package: linux/dist/ytray_<version>_<arch>.deb
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/common.sh"

if ! command -v dpkg-deb >/dev/null 2>&1; then
  echo "dpkg-deb not found; install dpkg (Debian/Ubuntu) or run in CI" >&2
  exit 1
fi

build_binary

STAGE="$OUT_DIR/deb/ytray_${VERSION}_${DEB_ARCH}"
rm -rf "$STAGE"
mkdir -p "$STAGE/DEBIAN"
stage_common "$STAGE"

INSTALLED_KB="$(du -sk "$STAGE/usr" | cut -f1)"
cat >"$STAGE/DEBIAN/control" <<EOF
Package: ytray
Version: ${VERSION}
Section: net
Priority: optional
Architecture: ${DEB_ARCH}
Maintainer: Yaklang <support@yaklang.io>
Installed-Size: ${INSTALLED_KB}
Depends: libc6 (>= 2.39), libx11-6, libxkbcommon0, libwayland-client0, libfontconfig1, libfreetype6
Recommends: google-chrome-stable | chromium
Homepage: https://yaklang.io/ytray/
Description: Multi-profile browser instance workbench
 YTray starts isolated Chrome/Chromium instances with their own user data
 directory, HTTP proxy and debugging port. It exposes MCP tools for local
 agents and supports optional desktop automation on X11 and Wayland.
EOF

DEB="$OUT_DIR/ytray_${VERSION}_${DEB_ARCH}.deb"
dpkg-deb --root-owner-group --build "$STAGE" "$DEB"
echo "package: $DEB"
