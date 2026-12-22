#!/bin/sh

set -eu

fail() { echo "$*" >&2; exit 1; }
sentry() { npx --yes sentry@4.9.0 "$@"; }

[ -d "${1:-}" ] || fail "say which folder has what symbols.sh kept"
from=$1
shift
list=$(mktemp)
trap 'rm -f "$list"' EXIT
find "$from" -type f \( -path '*.dSYM/*/DWARF/*' -o -not -path '*.dSYM/*' \) > "$list"
[ -s "$list" ] || fail "there's nothing in $from"
while read -r program; do
  sentry debug-files check --json "$program" < /dev/null |
    jq -e '.is_usable and (.objects | length > 0 and all(.hasDebugInfo))' > /dev/null ||
    fail "$program can't turn a crash into lines of code"
done < "$list"
sentry debug-files upload "$from" "$@"
