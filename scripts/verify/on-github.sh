#!/bin/sh

set -eu
cd "$(dirname "$0")/../.."

fail() { echo "$*" >&2; exit 1; }
[ $# = 3 ] || fail "usage: on-github.sh <signed files> <scenario> <report>"
from=$(cd "$1" && pwd)
only=$2
report=$3
read -r version commit < "$from/build"
releases=$(mktemp -d)
mkdir "$releases/$version"
cp "$from"/* "$releases/$version/"
rm "$releases/$version/build"
last=$(scripts/verify/previous.sh "$version")
[ -n "$last" ] || fail "GitHub says no release before $version"
if [ "$only" = mac-update ] || [ "$only" = linux ]; then
  gh release download "v$last" --dir "$releases/$last"
  for its in $(git rev-list origin/main -- web/site/public/releases/notice); do
    git show "$its:web/site/public/releases/notice" > "$releases/$last/notice" 2> /dev/null || continue
    ! grep -qx "version $last" "$releases/$last/notice" || break
  done
  grep -qx "version $last" "$releases/$last/notice" || fail "main never had a notice that offers $last"
  set -- --previous "$releases/$last"
else
  set --
fi
unset GH_TOKEN
. scripts/keys.sh
mkdir -p "$report"
if [ "$only" = linux ]; then
  docker build --quiet --build-arg VERIFY_UID="$(id -u)" --tag meh-verify scripts/verify
  scripts/verify/linux-image.sh
  git show "$commit:scripts/install.sh" > "$report/install.sh"
  only=inspect,command,app,update
  set -- "$@" --installer "$report/install.sh"
else
  set -- "$@" --here
  while :; do { date; uptime; ps -Aro pcpu,comm | sed 6q; } >> "$report/$only-busy.log"; sleep 10; done &
  trap "kill $!" EXIT
fi
node scripts/verify/verify.mjs "$releases/$version" --only "$only" --version "$version" --commit "$commit" --last "$last" "$@" \
  --keys "$MEH_RELEASE_KEYS" --nightly-keys "$MEH_NIGHTLY_KEYS" --report "$report"
