#!/bin/sh

set -eu
cd "$(dirname "$0")/.."

fail() { echo "$*" >&2; exit 1; }
quote() { printf "'%s'" "$(printf %s "$1" | sed "s/'/'\\\\''/g")"; }

host=${1:-}
case "$host" in
  '' | -*) fail 'say which device, as you would type it after ssh: ./dev send atlas' ;;
esac
shift

link=''
if [ "${1:-}" = --join ]; then
  [ $# = 1 ] || fail '--join takes nothing else'
  meh=$(command -v meh || echo "$HOME/.local/bin/meh")
  said=$("$meh" setup code) || fail "to join $host to a gateway elsewhere, get a link there with meh setup code, then: ./dev send $host setup join '<link>'"
  link=$(echo "$said" | grep -o 'https://[^ ]*' | head -n 1)
fi

folder=$(mktemp -d)
there() { ssh -o ControlPath="$folder/ssh" "$@"; }
finish() {
  there -O exit -- "$host" 2> /dev/null || true
  rm -rf "$folder"
}
trap finish EXIT
trap 'exit 1' INT TERM HUP

there -o ControlMaster=yes -o ServerAliveInterval=15 -fN -- "$host" || fail "couldn't connect to $host"
about=$(there -- "$host" 'uname -sm; id -u')
kind=$(echo "$about" | sed -n 1p)
[ "$(echo "$about" | sed -n 2p)" != 0 ] || fail "connect as yourself, not root: ./dev send you@$host"

[ "${kind%% *}" = "$(uname -s)" ] || fail "$host has $kind, and mehd for that can't be built on $(uname -s)"
case "$kind" in
  'Linux x86_64') target=x86_64-unknown-linux-musl ;;
  'Linux aarch64') target=aarch64-unknown-linux-musl ;;
  'Darwin x86_64') target=x86_64-apple-darwin ;;
  'Darwin arm64') target=aarch64-apple-darwin ;;
  *) fail "there's no mehd for $kind" ;;
esac
[ "${kind%% *}" = Darwin ] || [ "$kind" = "$(uname -sm)" ] || fail "$host has $kind, so its mehd has to be built on one like it"
rustup target list --installed | grep -qx "$target" || fail "run this first: rustup target add $target"

MEH_VERSION=${MEH_VERSION:-$(scripts/version.sh)}
export MEH_VERSION
echo "building mehd $MEH_VERSION for $host"
cargo build --locked --release -p mehd --target "$target"
scripts/symbols.sh "${CARGO_TARGET_DIR:-target}/$target/release/mehd" "$folder/mehd"

echo "copying it to $host"
there -C -- "$host" 'mkdir -p "$HOME/.local/bin" && cat > "$HOME/.local/bin/mehd.new"' < "$folder/mehd"
there -- "$host" 'cd "$HOME/.local/bin" && chmod 755 mehd.new && ./mehd.new --version && mv -f mehd.new mehd && ln -sf mehd meh'

if [ $# = 0 ] || [ -n "$link" ]; then
  todo="link=$(quote "$link")
$(cat << 'THERE'
meh=$HOME/.local/bin/meh
try() {
  said=$("$meh" "$@" 2>&1) && echo "$said" && return
  echo "$said" >&2
  case "$said" in *"couldn't start mehd"*) ;; *) return 1 ;; esac
  echo 'trying that once more' >&2
  "$meh" "$@"
}
role=$(sed -n 's/^    "role": *"\([a-z]*\)".*/\1/p' "${MEH_HOME:-$HOME/.meh}/meh.json" 2> /dev/null)
if [ "$role" = worker ]; then
  try start && "$meh" status
elif [ -n "$link" ]; then
  try setup join "$link"
else
  try setup gateway
fi
THERE
)"
else
  todo='exec "$HOME/.local/bin/meh"'
  for word in "$@"; do todo="$todo $(quote "$word")"; done
fi
terminal=-T
[ ! -t 0 ] || terminal=-t
there "$terminal" -- "$host" 'exec "$SHELL" -lic '"$(quote "exec sh -c $(quote "$todo")")"
