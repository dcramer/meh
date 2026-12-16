#!/bin/sh

set -eu
cd "$(dirname "$0")/.."
repo=$PWD
copy=$repo/target/staged/meh
enough_gigabytes=30

mkdir -p "$repo/target/staged"
exec 9> "$repo/target/staged/lock"
if command -v flock > /dev/null && ! flock --nonblock 9; then
  echo 'waiting for another ./dev test --staged to end'
  flock 9
  mkdir -p "$repo/target/staged"
fi

changes=$repo/target/staged/changes
git -c core.quotePath=false diff --cached --name-only --no-renames > "$changes"
if [ $# != 0 ]; then
  :
elif [ -s "$changes" ]; then
  set -- ./dev test --changes "$changes"
else
  echo "nothing is staged, so this tests the last commit"
  set -- ./dev test
fi
tree=$(git write-tree)
unset GIT_INDEX_FILE GIT_DIR GIT_WORK_TREE

if [ ! -d "$copy/.git" ]; then
  mkdir -p "$copy"
  git init --quiet "$copy"
  git rev-parse --path-format=absolute --git-path objects > "$copy/.git/objects/info/alternates"
fi
git -C "$copy" read-tree --reset -u "$tree"
git -C "$copy" clean --force -d --quiet

for folder in web/conversation web/site; do
  installed=node_modules/.package-lock.json
  [ -f "$repo/$folder/$installed" ] || continue
  if ! cmp -s "$repo/$folder/$installed" "$copy/$folder/$installed"; then
    rm -rf "$copy/$folder/node_modules"
    cp -R "$repo/$folder/node_modules" "$copy/$folder/node_modules"
  fi
done

[ -d "$repo/target/staged/build" ] || node "$repo/scripts/warm.mjs"

tidy() {
  free=$(df -Pk "$repo" | awk 'END { print int($4 / 1048576) }')
  [ "$free" -lt "$enough_gigabytes" ] || return 0
  rm -rf "$repo/target/staged"
  echo "deleted target/staged, because only $free GB is free"
}
trap tidy EXIT
trap 'exit 1' INT TERM

export CARGO_TARGET_DIR="$repo/target/staged/build"
export CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0
cd "$copy"
"$repo/scripts/keep-log.sh" staged "$@"
