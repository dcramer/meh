#!/bin/sh

set -eu
cd "$(dirname "$0")/.."

list=crates/mehd/src/steps.txt
kept=$(git show "refs/remotes/origin/main:$list" 2> /dev/null) || kept=$(git show "refs/heads/main:$list" 2> /dev/null) ||
  { echo "couldn't read which database steps main has. Run: git fetch origin" >&2; exit 1; }
all=$(cat)
[ -n "$all" ] || { echo "that mehd didn't say which database steps it has" >&2; exit 1; }
new=$(printf '%s\n' "$all" | { grep -vxF -e "$kept" || true; })
[ -z "$new" ] || {
  echo "this changes the database in a way that main doesn't yet, so no later meh could open what it leaves behind:
$new
Push that to main first, or try it with ./dev look" >&2
  exit 1
}
