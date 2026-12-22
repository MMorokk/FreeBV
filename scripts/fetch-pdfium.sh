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

# Changing this needs new checksums below.
pinned=chromium/8193
release=${PDFIUM_RELEASE:-$pinned}
if [ "$release" = latest ]; then
  url="https://github.com/bblanchon/pdfium-binaries/releases/latest/download/pdfium-$platform.tgz"
else
  url="https://github.com/bblanchon/pdfium-binaries/releases/download/$release/pdfium-$platform.tgz"
fi

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
echo "fetching $url"
curl -fsSL --retry 4 -o "$tmp/pdfium.tgz" "$url"
if [ "$release" = "$pinned" ]; then
  # A release tag can be moved; these are the files FreeBV was built with.
  case "$platform" in
    linux-x64) sum=36c4e0662cd8189e43a67632dc39ed895ff80d68d51213058f17cc2d186845d3 ;;
    linux-arm64) sum=b1277515589da87eff56325f56cbd2cf1c7e5a0cf9ab5ef82af46f3690d36792 ;;
    win-x64) sum=7af887b8d1644395b5b2f536c67e58c8901e6cd5d3ae78b6d1aa94e6cb92017f ;;
    mac-arm64) sum=c300f2e27aa33b08d68ca0170491a0d99197eea932f63b817d57745d0ab22ca0 ;;
    mac-x64) sum=01d8ffa1fb48a26ce0a397a10f2e2190be2dafeac66342521e57c9752a4e7cf0 ;;
    mac-univ) sum=e40e96682bb8bd022dcde0847a7dda10520ad10c69cf9c664c0db16377d95b61 ;;
    *) echo "no checksum for $platform" >&2; exit 2 ;;
  esac
  if command -v sha256sum >/dev/null 2>&1; then
    got=$(sha256sum "$tmp/pdfium.tgz")
  else
    got=$(shasum -a 256 "$tmp/pdfium.tgz")
  fi
  # GNU tools put a backslash first when the path has one (Windows).
  got=${got#\\}
  if [ "${got%% *}" != "$sum" ]; then
    echo "checksum mismatch for $url" >&2
    exit 1
  fi
fi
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
