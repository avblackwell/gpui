#!/usr/bin/env bash
# Builds the browser version of Design Studio into target/web (or the folder given):
# index.html, studio.js and studio_bg.wasm, to serve from any static web server.
#
# Needs the wasm32-unknown-unknown target (rust-toolchain.toml installs it) and
# wasm-bindgen-cli at the version in Cargo.lock. wasm-opt is left out: compressed, its
# output was no smaller, and the older binaryen that Linux distributions ship breaks
# the module.
set -euo pipefail

root="$(cd "$(dirname "$0")/../../.." && pwd)"
out="${1:-$root/target/web}"
cd "$root"

want="$(awk '/^name = "wasm-bindgen"$/ { getline; gsub(/version = |"/, ""); print; exit }' Cargo.lock)"
have="$(wasm-bindgen --version 2>/dev/null | awk '{ print $2 }' || true)"
if [ "$have" != "$want" ]; then
  echo "error: wasm-bindgen $want is needed (found ${have:-none})." >&2
  echo "       cargo install wasm-bindgen-cli --version $want --locked" >&2
  exit 1
fi

cargo build --profile web -p studio --target wasm32-unknown-unknown
rm -rf "$out"
mkdir -p "$out"
wasm-bindgen --target web --no-typescript --remove-name-section --remove-producers-section \
  --out-dir "$out" \
  target/wasm32-unknown-unknown/web/studio.wasm
cp crates/studio/web/index.html "$out/"
echo "Built $out ($(du -sh "$out/studio_bg.wasm" | cut -f1) of WebAssembly)."
echo "Try it: python3 -m http.server -d \"$out\" 8000, then open http://localhost:8000"
