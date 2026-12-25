#!/bin/sh

set -eu
export SENTRY_ORG=meh-21 SENTRY_PROJECT=meh

fail() { echo "$*" >&2; exit 1; }
sentry() { npx --yes sentry@4.9.0 "$@"; }

[ $# = 1 ] && [ -d "$1" ] || fail "say which folder has what symbols.sh kept"
from=$1
list=$(mktemp)
trap 'rm -f "$list"' EXIT
find "$from" -type f \( -path '*.dSYM/*/DWARF/*' -o -not -path '*.dSYM/*' \) > "$list"
[ -s "$list" ] || fail "there's nothing in $from"
while read -r program; do
  sentry debug-files check --json "$program" < /dev/null |
    node -e 'const { is_usable, objects } = JSON.parse(fs.readFileSync(0, "utf8")); process.exit(is_usable && objects.length && objects.every((each) => each.hasDebugInfo) ? 0 : 1)' ||
    fail "$program can't turn a crash into lines of code"
done < "$list"
sentry debug-files upload "$from" --no-wait
