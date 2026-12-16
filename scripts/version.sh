#!/bin/sh

set -eu
cd "$(dirname "$0")/.."

fail() { echo "$*" >&2; exit 1; }

version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' Cargo.toml)
[ -n "$version" ] || fail "couldn't find the version in Cargo.toml"
commit=$(git rev-parse --verify --quiet HEAD) || fail "only a git checkout knows which build it is. MEH_VERSION can say it"
[ "$(git rev-parse --is-shallow-repository)" = false ] || fail "this needs every commit to count them. Run: git fetch --unshallow --tags"

changed=''
git diff --quiet HEAD -- || changed=.changed
released=$(git rev-parse --verify --quiet "refs/tags/v$version^{commit}" || true)
if [ "$released" = "$commit" ] && [ -z "$changed" ]; then
  echo "$version"
  exit
fi
[ "${GITHUB_REF_TYPE:-}" != tag ] || fail "this is a release, but it isn't exactly v$version"
[ -z "$released" ] || version=${version%.*}.$((${version##*.} + 1))
echo "$version-dev.$(git rev-list --count HEAD)+$(git rev-parse --short=7 HEAD)$changed"
