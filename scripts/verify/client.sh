#!/bin/sh

set -eu
cd "$(dirname "$0")/../.."

target=x86_64-unknown-linux-musl
rustup target list --installed | grep -qx "$target" || { echo "run this first: rustup target add $target" >&2; exit 1; }
CARGO_ZIGBUILD_ZIG_PATH=$(scripts/zig.sh) || { echo 'run ./dev setup first' >&2; exit 1; }
export CARGO_ZIGBUILD_ZIG_PATH
cargo zigbuild --locked --package meh-client --bin meh-verify --target "$target"
kept=${XDG_CACHE_HOME:-$HOME/.cache}/meh-dev/verify/client
mkdir -p "$kept"
cp "${CARGO_TARGET_DIR:-target}/$target/debug/meh-verify" "$kept/"
