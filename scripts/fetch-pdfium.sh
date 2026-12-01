#!/usr/bin/env bash
# Downloads a prebuilt pdfium library (BSD-3-Clause / Apache-2.0) from
# https://github.com/bblanchon/pdfium-binaries into a folder.
#
#   scripts/fetch-pdfium.sh <dest-dir> [platform]
#
# platform: linux-x64, linux-arm64, win-x64, mac-arm64, mac-x64 or mac-univ.
# Defaults to the machine running the script. PDFIUM_RELEASE picks a release
# tag (default: the pinned one below, so every build gets the same
# pdfium); "latest" takes the newest.
#
# Puts the library (libpdfium.so, pdfium.dll or libpdfium.dylib) and
# PDFIUM-LICENSE in <dest-dir>. FreeBV finds the library next to its
# executable, or wherever FREEBV_PDFIUM points.
set -euo pipefail

dest=${1:?usage: fetch-pdfium.sh <dest-dir> [platform]}
platform=${2:-}
if [ -z "$platform" ]; then
  case "$(uname -s)-$(uname -m)" in
    Linux-x86_64) platform=linux-x64 ;;
    Linux-aarch64) platform=linux-arm64 ;;
    Darwin-arm64) platform=mac-arm64 ;;
    Darwin-x86_64) platform=mac-x64 ;;
    MINGW*|MSYS*|CYGWIN*) platform=win-x64 ;;
    *) echo "unknown platform, pass one" >&2; exit 2 ;;
  esac
fi

release=${PDFIUM_RELEASE:-chromium/8193}
if [ "$release" = latest ]; then
  url="https://github.com/bblanchon/pdfium-binaries/releases/latest/download/pdfium-$platform.tgz"
else
  url="https://github.com/bblanchon/pdfium-binaries/releases/download/$release/pdfium-$platform.tgz"
fi

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
echo "fetching $url"
curl -fsSL --retry 4 -o "$tmp/pdfium.tgz" "$url"
tar -xzf "$tmp/pdfium.tgz" -C "$tmp"
mkdir -p "$dest"
case "$platform" in
  win-*) cp "$tmp/bin/pdfium.dll" "$dest/" ;;
  mac-*) cp "$tmp/lib/libpdfium.dylib" "$dest/" ;;
  *) cp "$tmp/lib/libpdfium.so" "$dest/" ;;
esac
cp "$tmp/LICENSE" "$dest/PDFIUM-LICENSE"
if [ -f "$tmp/VERSION" ]; then
  echo "pdfium $(tr '\n' ' ' < "$tmp/VERSION")"
fi
