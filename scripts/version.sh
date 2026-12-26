#!/bin/sh

set -eu
cd "$(dirname "$0")/.."

fail() { echo "$*" >&2; exit 1; }

case "${1:-}" in
  '' | --build | --name) ;;
  *) fail "don't know $1" ;;
esac
commit=$(git rev-parse --verify --quiet HEAD) || fail "only a git checkout knows which build it is. MEH_VERSION and MEH_BUILD can say it"
[ "$(git rev-parse --is-shallow-repository)" = false ] || fail "this needs every commit to count them. Run: git fetch --unshallow --tags"

on_main=$commit
for main in refs/remotes/origin/main refs/heads/main; do
  git rev-parse --verify --quiet "$main^{commit}" > /dev/null || continue
  on_main=$(git merge-base HEAD "$main") || fail "this has no commit in common with main"
  break
done
build=$(git rev-list --count "$on_main")
[ "${1:-}" != --build ] || { echo "$build"; exit; }

tags=$(git tag --merged HEAD --sort=-version:refname -l 'v*')
last=$(printf '%s\n' "$tags" | grep -xE 'v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)' | head -1)
changed=''
git diff --quiet HEAD -- || changed=.changed
if [ -n "$last" ] && [ "$(git rev-parse "refs/tags/$last^{commit}")" = "$commit" ] && [ -z "$changed" ]; then
  [ "$on_main" = "$commit" ] || fail "$last isn't on main, so it could lack what a later build needs"
  echo "${last#v}"
  exit
fi
previous=${last:-v0.0.0}
minor=${previous%.*}
version=${minor%%.*}
version=${version#v}.$((${minor##*.} + 1)).0
[ "${1:-}" != --name ] || { echo "$version"; exit; }
echo "$version-dev.$build+$(git rev-parse --short=7 HEAD)$changed"
