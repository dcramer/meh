#!/bin/sh

set -eu
cd "$(dirname "$0")/.."

fail() { echo "$*" >&2; exit 1; }

only_asks=''
fleet=''
no_wait=''
while [ $# -gt 0 ]; do
  case "$1" in
    --runs) only_asks=yes; shift ;;
    --fleet) only_asks=yes; fleet=--fleet; shift ;;
    --no-wait) no_wait=--no-wait; shift ;;
    *) break ;;
  esac
done
from=${1:-}
program=$from/mehd-$(scripts/kind.sh)
[ -z "$only_asks" ] || [ -n "$from" ] || program=$(scripts/mehd-here.sh) || exit
[ -f "$program" ] || fail 'say which folder has the mehds, with the one for this computer'

speaks=$(mktemp -d)
trap 'rm -rf "$speaks"' EXIT
trap 'exit 1' INT TERM HUP
install -m 755 "$program" "$speaks/mehd"
ln -s mehd "$speaks/meh"

system32=$(wslpath 'C:\Windows\System32' 2> /dev/null || true)
if [ -z "${MEH_APP_HOME:-}" ] && [ -d "$system32" ]; then
  its=$(cd "$system32" && WindowsPowerShell/v1.0/powershell.exe -NoProfile -NonInteractive \
    -Command '[Environment]::GetFolderPath("UserProfile")' < /dev/null | tr -d '\r')
  its=$(wslpath "$its")/.meh/app
  role=$(sed -n 's/^    "role": *"\([a-z]*\)".*/\1/p' "${MEH_HOME:-$HOME/.meh}/meh.json" 2> /dev/null || true)
  if [ "$role" != gateway ] && grep -q '^  "paired": {' "$its/app.json" 2> /dev/null; then
    MEH_APP_HOME=$its
    export MEH_APP_HOME
  fi
fi

if [ -n "$only_asks" ]; then
  if [ -n "$fleet" ]; then
    "$speaks/mehd" gateway-runs --fleet 2> /dev/null || "$speaks/mehd" gateway-runs
  else
    "$speaks/mehd" gateway-runs
  fi
else
  "$speaks/meh" update --from "$from" $no_wait
fi
