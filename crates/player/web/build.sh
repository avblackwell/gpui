#!/usr/bin/env bash
# Builds the browser version of the Design Player into target/web-player (or the folder
# given): index.html, design-player.js and design-player_bg.wasm. Put a bundle that Design
# Studio exported beside them as design.qmlbundle, or open the page with
# ?design=<url of a bundle>, and serve the folder from any static web server.
#
# Needs the wasm32-unknown-unknown target and wasm-bindgen-cli at the version in
# Cargo.lock, as crates/studio/web/build.sh does.
set -euo pipefail

root="$(cd "$(dirname "$0")/../../.." && pwd)"
out="${1:-$root/target/web-player}"
cd "$root"

want="$(awk '/^name = "wasm-bindgen"$/ { getline; gsub(/version = |"/, ""); print; exit }' Cargo.lock)"
have="$(wasm-bindgen --version 2>/dev/null | awk '{ print $2 }' || true)"
if [ "$have" != "$want" ]; then
  echo "error: wasm-bindgen $want is needed (found ${have:-none})." >&2
  echo "       cargo install wasm-bindgen-cli --version $want --locked" >&2
  exit 1
fi

cargo build --profile web -p player --bin design-player --target wasm32-unknown-unknown
rm -rf "$out"
mkdir -p "$out"
wasm-bindgen --target web --no-typescript --remove-name-section --remove-producers-section \
  --out-dir "$out" \
  target/wasm32-unknown-unknown/web/design-player.wasm
cp crates/player/web/index.html "$out/"
echo "Built $out ($(du -sh "$out/design-player_bg.wasm" | cut -f1) of WebAssembly)."
echo "Add a design: copy an exported bundle to $out/design.qmlbundle, then serve the folder."
