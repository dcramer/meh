#!/bin/sh

set -eu
cd "$(dirname "$0")/../.."

kept=${XDG_CACHE_HOME:-$HOME/.cache}/meh-dev/verify/client
mkdir -p "$kept"
if [ "$(uname -s)" = Darwin ]; then
  target=$([ "$(uname -m)" = arm64 ] && echo aarch64 || echo x86_64)-apple-darwin
  cargo build --locked --package meh-client --bin meh-verify --target "$target"
  cp "${CARGO_TARGET_DIR:-target}/$target/debug/meh-verify" "$kept/"
  exit
fi
target=x86_64-unknown-linux-musl
rustup target list --installed | grep -qx "$target" || { echo "run this first: rustup target add $target" >&2; exit 1; }
if [ "${GITHUB_ACTIONS:-}" = true ]; then
  cargo build --locked --package meh-client --bin meh-verify --target "$target"
else
  CARGO_ZIGBUILD_ZIG_PATH=$(command -v zig) || { echo 'this needs the tools in mise.toml. Put mise x -- before it' >&2; exit 1; }
  export CARGO_ZIGBUILD_ZIG_PATH
  cargo zigbuild --locked --package meh-client --bin meh-verify --target "$target"
fi
cp "${CARGO_TARGET_DIR:-target}/$target/debug/meh-verify" "$kept/"
