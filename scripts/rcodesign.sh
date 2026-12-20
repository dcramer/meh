#!/bin/sh

set -eu

version=0.29.0
case "$(uname -m)" in
  x86_64) sum=dbe85cedd8ee4217b64e9a0e4c2aef92ab8bcaaa41f20bde99781ff02e600002 ;;
  aarch64) sum=4af92c87ddf52f5f2d1258a3b4e56c7dcb8f1b2468df744976c5f139e031961f ;;
  *) echo "there's no rcodesign here for $(uname -m)" >&2; exit 1 ;;
esac
name=apple-codesign-$version-$(uname -m)-unknown-linux-musl
kept=${XDG_CACHE_HOME:-$HOME/.cache}/meh-dev
folder=$kept/rcodesign-$version

case "${1:-}" in
  --install)
    [ ! -x "$folder/rcodesign" ] || exit 0
    mkdir -p "$kept"
    work=$(mktemp -d "$kept/new.XXXXXX")
    trap 'rm -rf "$work"' EXIT
    trap 'exit 1' INT TERM
    curl -fL --proto '=https' -o "$work/packed" \
      "https://github.com/indygreg/apple-platform-rs/releases/download/apple-codesign%2F$version/$name.tar.gz"
    echo "$sum  $work/packed" | sha256sum -c --quiet
    tar -xzf "$work/packed" -C "$work"
    rm -rf "$folder"
    mv "$work/$name" "$folder"
    ;;
  '')
    [ -x "$folder/rcodesign" ] || exit 1
    echo "$folder/rcodesign"
    ;;
  *) echo "don't know $1. There's --install" >&2; exit 1 ;;
esac
