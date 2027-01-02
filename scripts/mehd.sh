#!/bin/sh

set -eu
cd "$(dirname "$0")/.."

fail() { echo "$*" >&2; exit 1; }

release=''
if [ "${1:-}" = --release ]; then release=$1; shift; fi
[ $# -gt 0 ] || fail 'say which folder to put mehd in, and for which kinds. Without one, it is every kind'
to=$1
shift

system=$(uname -s)

target_of() {
  case "$1" in
    linux-x64) echo x86_64-unknown-linux-musl ;;
    linux-arm64) echo aarch64-unknown-linux-musl ;;
    darwin-x64) echo x86_64-apple-darwin ;;
    darwin-arm64) echo aarch64-apple-darwin ;;
    *) fail "there's no mehd for $1" ;;
  esac
}

kinds=${*:-linux-x64 linux-arm64 darwin-x64 darwin-arm64}
installed=$(rustup target list --installed)
with_xcode='' with_zig=''
for kind in $kinds; do
  target=$(target_of "$kind")
  echo "$installed" | grep -qx "$target" || fail "run this first: rustup target add $target"
  case "$system-$kind" in
    Darwin-darwin-*) with_xcode="$with_xcode --target $target" ;;
    *) with_zig="$with_zig --target $target" ;;
  esac
done

MEH_VERSION=${MEH_VERSION:-$(scripts/version.sh)}
MEH_BUILD=${MEH_BUILD:-$(scripts/version.sh --build)}
export MEH_VERSION MEH_BUILD
. scripts/built-in.sh
echo "building mehd $MEH_VERSION for $(echo "$kinds" | sed 's/ /, /g')"

if [ "$system" = Darwin ] && [ -n "${MAC_SIGN:-}" ] && [ -z "${MAC_IDENTITY:-}" ]; then
  fail "MAC_SIGN is set, but MAC_IDENTITY isn't"
fi
if [ -n "$with_zig" ]; then
  command -v cargo-zigbuild > /dev/null || fail 'this needs the tools in mise.toml. Put mise x -- before it'
  CARGO_ZIGBUILD_ZIG_PATH=$(command -v zig) || fail 'this needs the tools in mise.toml. Put mise x -- before it'
  export CARGO_ZIGBUILD_ZIG_PATH
  zig_tools=${XDG_CACHE_HOME:-$HOME/.cache}/meh-dev/zig-tools
  mkdir -p "$zig_tools"
  for target in x86_64-unknown-linux-musl aarch64-unknown-linux-musl; do
    for tool in ar ranlib; do
      [ ! -x "$zig_tools/$target-$tool" ] || continue
      printf '#!/bin/sh\nexec "$CARGO_ZIGBUILD_ZIG_PATH" %s "$@"\n' "$tool" > "$zig_tools/$target-$tool.$$"
      chmod +x "$zig_tools/$target-$tool.$$"
      mv "$zig_tools/$target-$tool.$$" "$zig_tools/$target-$tool"
    done
  done
  PATH="$zig_tools:$PATH"
  export PATH
  export X86_64_UNKNOWN_LINUX_MUSL_LDFLAGS="${X86_64_UNKNOWN_LINUX_MUSL_LDFLAGS:-}"
  export AARCH64_UNKNOWN_LINUX_MUSL_LDFLAGS="${AARCH64_UNKNOWN_LINUX_MUSL_LDFLAGS:-}"
fi
if [ "$system" != Darwin ]; then
  command -v rcodesign > /dev/null || fail 'this needs the tools in mise.toml. Put mise x -- before it'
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
  export SDKROOT
fi
. scripts/oldest-macos.sh
[ -z "$with_xcode" ] || cargo build --locked $release -p mehd $with_xcode
[ -z "$with_zig" ] || cargo zigbuild --locked $release -p mehd $with_zig

most=$(sed -n 's/^pub const MOST: u64 = \(.*\);$/\1/p' crates/meh-link/src/build.rs)
[ -n "$most" ] || fail "crates/meh-link/src/build.rs doesn't say how big mehd may be"
most=$(($most))
names_too=--names-too
[ -z "$release" ] || names_too=''
mkdir -p "$to"
for kind in $kinds; do
  built=${CARGO_TARGET_DIR:-target}/$(target_of "$kind")/$([ -n "$release" ] && echo release || echo debug)/mehd
  scripts/symbols.sh $names_too "$built" "$to/mehd-$kind"
  case "$kind" in
    darwin-*)
      scripts/mac-sign.sh tools.meh.mehd "$to/mehd-$kind"
      if [ "$system" = Darwin ]; then
        if [ -n "${MAC_IDENTITY:-}" ]; then
          scripts/mac-verify.sh --binary tools.meh.mehd "$to/mehd-$kind"
        else
          scripts/mac-verify.sh --ad-hoc --binary tools.meh.mehd "$to/mehd-$kind"
        fi
      fi
      ;;
  esac
  size=$(($(wc -c < "$to/mehd-$kind")))
  [ "$size" -le "$most" ] || fail "mehd-$kind is $size bytes, and no device takes more than $most"
done
