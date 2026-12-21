#!/bin/sh

set -eu
cd "$(dirname "$0")/.."

fail() { echo "$*" >&2; exit 1; }

without=debug
if [ "${1:-}" = --names-too ]; then without=all; shift; fi
[ $# = 2 ] || fail "say which program was built, and where to put it without its debug info"
built=$1
to=$2
[ -f "$built" ] || fail "there's no $built"
target=$(cargo metadata --format-version 1 --locked --no-deps | sed 's/.*"target_directory":"\([^"]*\)".*/\1/')
triple=$(basename "$(dirname "$(dirname "$built")")")
symbols="$target/symbols/$triple"
name=$(basename "$to")
mkdir -p "$symbols"
rm -rf "$symbols/$name" "$symbols/$name.dSYM"

case "$(uname -s)-$name" in
  *.exe)
    cp "$built" "$symbols/$name"
    x86_64-w64-mingw32-strip --strip-debug -o "$to" "$built"
    ;;
  Linux-* | *-mehd-linux-*)
    cp "$built" "$symbols/$name"
    libraries=$(rustc --print sysroot)/lib
    LD_LIBRARY_PATH=$libraries DYLD_LIBRARY_PATH=$libraries \
      "$(rustc --print target-libdir)/../bin/rust-objcopy" --strip-$without "$built" "$to"
    ;;
  *)
    dsymutil -o "$symbols/$name.dSYM" "$built"
    cp "$built" "$to"
    if [ "$without" = all ]; then strip "$to"; else strip -S "$to"; fi
    ;;
esac
