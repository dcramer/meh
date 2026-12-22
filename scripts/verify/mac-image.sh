#!/bin/sh

set -eu
cd "$(dirname "$0")/../.."

fail() { echo "$*" >&2; exit 1; }

base=ghcr.io/cirruslabs/macos-tahoe-base@sha256:f747a1980f560701c3f91ea5559371df4d12d2ff78a4b0bf34ba2d48135bb51a
image=meh-verify-mac
gigabytes_needed=80
oldest_macos=14
kept=${XDG_CACHE_HOME:-$HOME/.cache}/meh-dev/verify
node=node-v$(cat .node-version)-darwin-arm64.tar.gz
export TART_HOME="$kept/tart" TART_NO_AUTO_PRUNE=1
[ "$(sw_vers -productVersion | cut -d . -f 1)" -ge "$oldest_macos" ] || fail "the macOS VMs need macOS $oldest_macos or newer"
options=$(tart run --help)
for option in --vsock-socket --net-fd; do
  case "$options" in *"$option"*) ;; *) fail "this Tart is too old, it has no $option. Run: brew upgrade openai/tools/tart" ;; esac
done
mkdir -p "$TART_HOME"

cd scripts/verify
sum() { if command -v sha256sum > /dev/null; then sha256sum "$@"; else shasum -a 256 "$@"; fi; }
recipe=$({
  cat mac-image.sh mac-image.mjs mac-setup.sh macs.mjs receive.c screen.swift internet.mjs ../look/png.mjs ../../.node-version
  grep '^export const WALLPAPER' home.mjs
} | sum)
has() { tart list --quiet | grep -qx "$1"; }
if has "$image" && [ "$(cat "$kept/mac.recipe" 2> /dev/null)" = "$recipe" ]; then exit 0; fi

rm -f "$kept/mac.recipe"
if ! has "$base"; then
  [ "$(df -g "$kept" | awk 'NR == 2 { print $4 }')" -ge "$gigabytes_needed" ] || fail "the macOS image needs $gigabytes_needed GB of free space"
  echo "getting macOS, 27 GB. It stays in $TART_HOME, so this is only once"
  tart pull "$base"
fi
[ -f "$kept/$node" ] || {
  from=https://nodejs.org/dist/${node%-darwin-arm64.tar.gz}
  from=$(echo "$from" | sed 's|/node-v|/v|')
  curl -fsSL -o "$kept/$node.new" "$from/$node"
  [ "$(curl -fsSL "$from/SHASUMS256.txt" | awk -v name="$node" '$2 == name { print $1 }')" = "$(sum "$kept/$node.new" | cut -d ' ' -f 1)" ] ||
    fail "the download of Node is damaged"
  mv "$kept/$node.new" "$kept/$node"
}
echo "preparing the macOS image"
node mac-image.mjs "$base" "$kept/$node"
tart list --quiet --source oci | while read -r old; do
  case "$old" in "$base") ;; *) tart delete "$old" ;; esac
done
echo "$recipe" > "$kept/mac.recipe"
