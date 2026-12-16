#!/bin/sh

set -eu
cd "$(dirname "$0")/.."

fail() { echo "$*" >&2; exit 1; }

[ $# = 2 ] || fail "say which program was built, and where to put it without its debug info"
built=$1
to=$2
[ -f "$built" ] || fail "there's no $built"
target=$(cargo metadata --format-version 1 --locked --no-deps | sed 's/.*"target_directory":"\([^"]*\)".*/\1/')
symbols="$target/symbols"
name=$(basename "$built")
mkdir -p "$symbols"
rm -rf "$symbols/$name" "$symbols/$name.dSYM"

if [ "$(uname)" = Darwin ]; then
  dsymutil -o "$symbols/$name.dSYM" "$built"
  cp "$built" "$to"
  strip -S "$to"
else
  case "$name" in *.exe) strip=x86_64-w64-mingw32-strip ;; *) strip=strip ;; esac
  cp "$built" "$symbols/$name"
  "$strip" --strip-debug -o "$to" "$built"
fi
