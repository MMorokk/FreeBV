#!/bin/sh
# Builds the example and test plugins in plugins/ for the plugin host's
# tests and copies them to target/plugins/ (or $1).
# Needs: rustup target add wasm32-unknown-unknown
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
out=${1:-"$root/target/plugins"}
cargo build --manifest-path "$root/plugins/Cargo.toml" --locked --release \
    --target wasm32-unknown-unknown --target-dir "$root/target/plugin-build"
mkdir -p "$out"
for f in "$root"/target/plugin-build/wasm32-unknown-unknown/release/*.wasm; do
    cp "$f" "$out/"
done
ls -l "$out"
