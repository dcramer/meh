#!/bin/sh

set -eu

published=$(gh release list --limit 1000 --exclude-drafts --exclude-pre-releases --json tagName --jq '.[].tagName')
printf '%s\nv%s\n' "$published" "$1" | sed 's/^v//' | grep -xE '[0-9]+\.[0-9]+\.[0-9]+' | sort -Vu |
  awk -v now="$1" '$0 == now { exit } { last = $0 } END { print last }'
