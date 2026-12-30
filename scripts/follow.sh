#!/bin/sh

set -eu
cd "$(dirname "$0")/.."

keep() { echo "$*, so your devices keep the mehd they have" >&2; exit; }

is_on_main() {
  git diff --quiet HEAD -- || keep 'you changed something here'
  git merge-base --is-ancestor HEAD refs/remotes/origin/main 2> /dev/null || keep "this isn't what's on main"
}

made=''
found=0
why=$(scripts/mehd-here.sh 2>&1) || found=$?
if [ "$found" = 3 ]; then
  is_on_main
  echo "$why, so this puts one back first" >&2
  made=$(mktemp -d)
  trap 'rm -rf "$made"' EXIT
  trap 'exit 1' INT TERM HUP
  scripts/mehd.sh "$made" "$(scripts/kind.sh)" >&2 || keep "couldn't build mehd"
elif [ "$found" != 0 ]; then
  [ -z "$why" ] || keep "$why"
  exit 0
fi
runs=$(scripts/give.sh --runs ${made:+"$made"} 2> /dev/null) || keep "couldn't ask your gateway what it runs"
channel=$(echo "$runs" | cut -d ' ' -f 2)
number=$(echo "$runs" | cut -d ' ' -f 3)
if [ "$channel" != dev ]; then
  [ -z "$made" ] || keep "your gateway isn't on Dev"
  exit 0
fi

is_on_main
build=$(scripts/version.sh --build)
if [ -n "$made" ]; then
  [ "$number" -le "$build" ] || keep "your gateway runs build $number, which is newer than this checkout"
  scripts/mehd-here.sh "$made/mehd-$(scripts/kind.sh)" > /dev/null || keep "couldn't put it back"
else
  [ "$number" -lt "$build" ] || exit 0
fi
echo "$build"
