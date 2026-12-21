#!/bin/sh

set -eu
cd "$(dirname "$0")/.."

fail() { echo "$*" >&2; exit 1; }
quote() { printf "'%s'" "$(printf %s "$1" | sed "s/'/'\\\\''/g")"; }
first_steps() {
  cat << 'THERE'
meh=$HOME/.local/bin/meh
try() {
  "$meh" "$@" && return
  [ $? = 7 ] || return 1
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
}

host=${1:-}
case "$host" in
  '' | -*) fail 'say which device, as you would type it after ssh: ./dev send atlas' ;;
esac
shift

link=''
if [ "${1:-}" = --join ]; then
  [ $# = 1 ] || fail '--join takes nothing else'
  meh=$(command -v meh || echo "$HOME/.local/bin/meh")
  said=$("$meh" setup code --json) || fail "to join $host to a gateway elsewhere, get a link there with meh setup code, then: ./dev send $host setup join '<link>'"
  link=$(echo "$said" | sed -n 's/^  "link": "\([^"]*\)".*/\1/p')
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

case "$kind" in
  'Linux x86_64') kind=linux-x64 ;;
  'Linux aarch64') kind=linux-arm64 ;;
  'Darwin x86_64') kind=darwin-x64 ;;
  'Darwin arm64') kind=darwin-arm64 ;;
  *) fail "there's no mehd for $kind" ;;
esac

scripts/mehd.sh --release "$folder" "$kind"

echo "copying it to $host"
there -C -- "$host" 'mkdir -p "$HOME/.local/bin" && cat > "$HOME/.local/bin/mehd.new"' < "$folder/mehd-$kind"
there -- "$host" 'cd "$HOME/.local/bin" && chmod 755 mehd.new && ./mehd.new --version && mv -f mehd.new mehd && ln -sf mehd meh'

if [ $# = 0 ] || [ -n "$link" ]; then
  todo="link=$(quote "$link")
$(first_steps)"
else
  todo='exec "$HOME/.local/bin/meh"'
  for word in "$@"; do todo="$todo $(quote "$word")"; done
fi
todo='mkdir -p "${MEH_HOME:-$HOME/.meh}" && : > "${MEH_HOME:-$HOME/.meh}/takes-own-builds" || exit
'"$todo"
terminal=-T
[ ! -t 0 ] || terminal=-t
there "$terminal" -- "$host" 'exec "$SHELL" -lic '"$(quote "exec sh -c $(quote "$todo")")"
