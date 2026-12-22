#!/bin/sh

set -eu
cd "$(dirname "$0")/.."

fail() { echo "$*" >&2; exit 1; }

ref=${1:-}
[ -n "$ref" ] || fail "say which tag or commit"
commit=$(git rev-parse --verify --quiet "refs/tags/$ref^{commit}") ||
  commit=$(printf '%s\n' "$ref" | grep -xE '[0-9a-f]{40}' | xargs -I{} git rev-parse --verify --quiet '{}^{commit}') && [ -n "$commit" ] ||
  fail "there's no tag and no whole commit $ref here"
git merge-base --is-ancestor "$commit" refs/remotes/origin/main || fail "$ref isn't on main, so nothing is built from it"
case "$ref" in
  v*)
    version=$(git show "$commit:Cargo.toml" | sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p')
    [ "$ref" = "v$version" ] || fail "the tag is $ref, but Cargo.toml says $version there"
    ;;
esac
echo "$commit"
