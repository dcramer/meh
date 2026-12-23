#!/bin/sh

set -eu
cd "$(dirname "$0")/.."

fail() { echo "$*" >&2; exit 1; }

[ $# = 0 ] || fail 'this takes nothing else'
command -v cargo-deny > /dev/null || fail 'run it with mise: mise audit-packages'
found=''
cargo deny --locked check advisories sources || found=yes
cargo deny --locked --manifest-path crates/meh-extensions/engine/Cargo.toml --config deny.toml check advisories sources || found=yes
for folder in web/conversation web/site agents; do
  echo "$folder"
  npm --prefix "$folder" audit --package-lock-only || found=yes
done
[ -z "$found" ] || fail 'found something. deny.toml can leave out a Rust one, with the reason'
