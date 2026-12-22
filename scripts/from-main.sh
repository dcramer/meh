#!/bin/sh

set -eu
cd "$(dirname "$0")/.."

fail() { echo "$*" >&2; exit 1; }

ref=${1:-}
[ -n "$ref" ] || fail "say which tag or commit"
case "$ref" in
  refs/tags/v*) ref=${ref#refs/tags/} ;;
  refs/*) fail "a release is a tag such as v0.2.0, not ${ref#refs/tags/}" ;;
esac
commit=$(git rev-parse --verify --quiet "refs/tags/$ref^{commit}") ||
  commit=$(printf '%s\n' "$ref" | grep -xE '[0-9a-f]{40}' | xargs -I{} git rev-parse --verify --quiet '{}^{commit}') && [ -n "$commit" ] ||
  fail "there's no tag and no whole commit $ref here"
git merge-base --is-ancestor "$commit" refs/remotes/origin/main || fail "$ref isn't on main, so nothing is built from it"
case "$ref" in
  v*)
    version=$(git show "$commit:Cargo.toml" | sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p')
    [ "$ref" = "v$version" ] || fail "the tag is $ref, but Cargo.toml says $version there"
    [ -n "$(git show "$commit:release-notes/$version.md" 2> /dev/null)" ] ||
      fail "release-notes/$version.md has to say what's new for the people who use meh. Commit it, and tag that commit"
    git show "$commit:scripts/notice.txt" | grep -qx 'version latest' ||
      fail "scripts/notice.txt holds everybody at another version, so the notice wouldn't offer this one"
    ;;
esac
echo "$commit"
