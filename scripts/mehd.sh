#!/bin/sh

set -eu
cd "$(dirname "$0")/.."

fail() { echo "$*" >&2; exit 1; }

release=''
if [ "${1:-}" = --release ]; then release=$1; shift; fi
[ $# -gt 0 ] || fail 'say which folder to put mehd in, and for which kinds. Without one, it is every kind this computer can build'
to=$1
shift

system=$(uname -s)
if [ $# = 0 ]; then
  case "$system-$(uname -m)" in
    Linux-*) set -- linux-x64 linux-arm64 darwin-x64 darwin-arm64 ;;
    Darwin-x86_64) set -- darwin-x64 ;;
    Darwin-*) set -- darwin-arm64 ;;
  esac
fi

target_of() {
  case "$1" in
    linux-x64) echo x86_64-unknown-linux-musl ;;
    linux-arm64) echo aarch64-unknown-linux-musl ;;
    darwin-x64) echo x86_64-apple-darwin ;;
    darwin-arm64) echo aarch64-apple-darwin ;;
    *) fail "there's no mehd for $1" ;;
  esac
}

kinds=$*
installed=$(rustup target list --installed)
set --
for kind in $kinds; do
  case "$system-$kind" in
    Darwin-linux-*) fail "mehd for $kind can be built on Linux, but not on a Mac" ;;
  esac
  target=$(target_of "$kind")
  echo "$installed" | grep -qx "$target" || fail "run this first: rustup target add $target"
  set -- "$@" --target "$target"
done

MEH_VERSION=${MEH_VERSION:-$(scripts/version.sh)}
export MEH_VERSION
. scripts/built-in.sh
echo "building mehd $MEH_VERSION for $(echo "$kinds" | sed 's/ /, /g')"

if [ "$system" = Darwin ]; then
  cargo build --locked $release -p mehd "$@"
else
  scripts/rcodesign.sh > /dev/null && CARGO_ZIGBUILD_ZIG_PATH=$(scripts/zig.sh) || fail 'run ./dev setup first'
  sum=$(cat scripts/mac-frameworks/*.tbd | sha256sum | cut -c 1-12)
  SDKROOT=${XDG_CACHE_HOME:-$HOME/.cache}/meh-dev/mac-$sum
  for stub in scripts/mac-frameworks/*.tbd; do
    name=$(basename "$stub" .tbd)
    framework=$SDKROOT/System/Library/Frameworks/$name.framework
    [ ! -f "$framework/$name.tbd" ] || continue
    mkdir -p "$SDKROOT/usr/lib" "$framework"
    cp "$stub" "$framework/$name.tbd.$$"
    mv "$framework/$name.tbd.$$" "$framework/$name.tbd"
  done
  MACOSX_DEPLOYMENT_TARGET=12.0
  export CARGO_ZIGBUILD_ZIG_PATH SDKROOT MACOSX_DEPLOYMENT_TARGET
  cargo zigbuild --locked $release -p mehd "$@"
fi

mkdir -p "$to"
for kind in $kinds; do
  built=${CARGO_TARGET_DIR:-target}/$(target_of "$kind")/$([ -n "$release" ] && echo release || echo debug)/mehd
  scripts/symbols.sh "$built" "$to/mehd-$kind"
  case "$kind" in darwin-*) scripts/mac-sign.sh tools.meh.mehd "$to/mehd-$kind" ;; esac
done
