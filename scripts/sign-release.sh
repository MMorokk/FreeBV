#!/usr/bin/env bash
# Signs <dist>/SHA256SUMS for the release <tag> with the minisign secret key
# in $RELEASE_KEY, then checks the result against packaging/release.pub.
# Used by .github/workflows/release.yml.
#
# With no public key in packaging/release.pub, releases are unsigned and
# this does nothing. With one, a missing or wrong secret key is an error:
# installed copies of FreeBV would refuse the release.
set -euo pipefail

dist=$1
tag=$2
pub=${RELEASE_PUB:-$(dirname "$0")/../packaging/release.pub}

keys=$(grep -v '^[[:space:]]*#' "$pub" | tr -d ' \t\r' | grep . || true)
if [ -z "$keys" ]; then
  echo "No key in $pub: this release is not signed."
  exit 0
fi
if [ -z "${RELEASE_KEY:-}" ]; then
  echo "packaging/release.pub has a key, but the RELEASE_KEY secret is empty" >&2
  exit 1
fi
if ! command -v minisign >/dev/null 2>&1; then
  sudo apt-get update -qq
  sudo apt-get install -y -qq minisign
fi

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
(umask 077 && printf '%s\n' "$RELEASE_KEY" > "$tmp/key")
# The updater expects exactly this trusted comment (release_sign.rs).
minisign -S -s "$tmp/key" -m "$dist/SHA256SUMS" -t "FreeBV release $tag" < /dev/null

for k in $keys; do
  if minisign -V -q -P "$k" -m "$dist/SHA256SUMS" 2>/dev/null; then
    echo "Signed $tag; the signature matches $k."
    exit 0
  fi
done
echo "RELEASE_KEY does not belong to any key in packaging/release.pub" >&2
rm -f "$dist/SHA256SUMS.minisig"
exit 1
