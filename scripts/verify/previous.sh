#!/bin/sh

set -eu

if [ -n "${2:-}" ]; then
  for its in $(git rev-list origin/release-notice -- notice); do
    git show "$its:notice" > "$2" || exit 1
    if grep -qxF "version $1" "$2"; then exit 0; fi
  done
  echo "release-notice never offered $1" >&2
  exit 1
fi

published=$(gh release list --limit 1000 --exclude-drafts --exclude-pre-releases --json tagName --jq '.[].tagName')
printf '%s\nv%s\n' "$published" "$1" | sed 's/^v//' | grep -xE '[0-9]+\.[0-9]+\.[0-9]+' | sort -Vu |
  awk -v now="$1" '$0 == now { exit } { last = $0 } END { print last }'
