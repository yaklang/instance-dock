#!/usr/bin/env bash
# Build an RPM package: linux/dist/ytray-<version>-1.<arch>.rpm
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/common.sh"

if ! command -v rpmbuild >/dev/null 2>&1; then
  echo "rpmbuild not found; install rpm-build or run in CI" >&2
  exit 1
fi

build_binary

STAGE="$OUT_DIR/rpm/stage"
TOP="$OUT_DIR/rpm/topdir"
rm -rf "$STAGE" "$TOP"
mkdir -p "$STAGE" "$TOP"/{BUILD,BUILDROOT,RPMS,SOURCES,SPECS,SRPMS}
stage_common "$STAGE"

SPEC="$TOP/SPECS/ytray.spec"
cat >"$SPEC" <<EOF
Name:           ytray
Version:        ${VERSION}
Release:        1%{?dist}
Summary:        Multi-profile browser instance workbench
License:        Proprietary
URL:            https://yaklang.io/ytray/
Requires:       libX11
Requires:       libxkbcommon
Requires:       wayland
Requires:       fontconfig
Requires:       freetype
Recommends:     google-chrome-stable

%description
YTray starts isolated Chrome/Chromium instances with their own user data
directory, HTTP proxy and debugging port. It exposes MCP tools for local
agents and supports optional desktop automation on X11 and Wayland.

%install
mkdir -p %{buildroot}
cp -a ${STAGE}/. %{buildroot}/

%files
/usr/bin/ytray
/usr/share/applications/io.yaklang.ytray.desktop
/usr/share/metainfo/io.yaklang.ytray.metainfo.xml
/usr/share/ytray/BundledExtension
/usr/share/icons/hicolor/256x256/apps/io.yaklang.ytray.png
/usr/share/icons/hicolor/512x512/apps/io.yaklang.ytray.png

%changelog
EOF

rpmbuild -bb --define "_topdir $TOP" --target "$RPM_ARCH" "$SPEC"
RPM="$(find "$TOP/RPMS" -name 'ytray-*.rpm' -type f | head -1)"
if [[ -z "$RPM" ]]; then
  echo "rpmbuild produced no package" >&2
  exit 1
fi
cp "$RPM" "$OUT_DIR/"
echo "package: $OUT_DIR/$(basename "$RPM")"
