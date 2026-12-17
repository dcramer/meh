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
name=$(basename "$to")
mkdir -p "$symbols"
rm -rf "$symbols/$name" "$symbols/$name.dSYM"

if [ "$(uname)" = Darwin ]; then
  dsymutil -o "$symbols/$name.dSYM" "$built"
  cp "$built" "$to"
  strip -S "$to"
else
  cp "$built" "$symbols/$name"
  case "$name" in
    *.exe) x86_64-w64-mingw32-strip --strip-debug -o "$to" "$built" ;;
    *)
      LD_LIBRARY_PATH=$(rustc --print sysroot)/lib \
        "$(rustc --print target-libdir)/../bin/rust-objcopy" --strip-debug "$built" "$to"
      ;;
  esac
fi
