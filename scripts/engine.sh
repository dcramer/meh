#!/bin/sh

set -eu
cd "$(dirname "$0")/../crates/meh-extensions/engine"
rustup target add wasm32-wasip1
target=$(mktemp -d)
trap 'rm -rf "$target"' EXIT
CARGO_TARGET_DIR=$target cargo build --locked --release --target wasm32-wasip1
cp "$target/wasm32-wasip1/release/meh_extensions_engine.wasm" ../engine.wasm
