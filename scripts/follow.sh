#!/bin/sh

set -eu
cd "$(dirname "$0")/.."

keep() { echo "$*, so your devices keep the mehd they have" >&2; exit; }

if ! why=$(scripts/mehd-here.sh 2>&1); then
  [ -z "$why" ] || keep "$why"
  exit 0
fi
runs=$(scripts/give.sh --runs 2> /dev/null) || keep "couldn't ask your gateway what it runs"
channel=$(echo "$runs" | cut -d ' ' -f 2)
number=$(echo "$runs" | cut -d ' ' -f 3)
[ "$channel" = dev ] || exit 0

git diff --quiet HEAD -- || keep 'you changed something here'
git merge-base --is-ancestor HEAD refs/remotes/origin/main 2> /dev/null || keep "this isn't what's on main"
build=$(scripts/version.sh --build)
[ "$number" -lt "$build" ] || exit 0
echo "$build"
