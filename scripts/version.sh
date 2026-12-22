#!/bin/sh

set -eu
cd "$(dirname "$0")/.."

fail() { echo "$*" >&2; exit 1; }

version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' Cargo.toml)
[ -n "$version" ] || fail "couldn't find the version in Cargo.toml"
case "${1:-}" in
  '' | --build) ;;
  --name) echo "$version"; exit ;;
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

changed=''
git diff --quiet HEAD -- || changed=.changed
released=$(git rev-parse --verify --quiet "refs/tags/v$version^{commit}" || true)
if [ "$released" = "$commit" ] && [ -z "$changed" ]; then
  [ "$on_main" = "$commit" ] || fail "v$version isn't on main, so it could lack what a later build needs"
  echo "$version"
  exit
fi
[ "${GITHUB_REF_TYPE:-}" != tag ] || fail "this is a release, but it isn't exactly v$version"
[ -z "$released" ] || version=${version%.*}.$((${version##*.} + 1))
echo "$version-dev.$build+$(git rev-parse --short=7 HEAD)$changed"
