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
case "$ref" in
  v*) printf '%s' "$ref" | tr '\n' ' ' | grep -qxE 'v[0-9]+\.[0-9]+\.[0-9]+' || fail "expected a release tag"
      object=refs/tags/$ref ;;
  *) printf '%s' "$ref" | tr '\n' ' ' | grep -qxE '[0-9a-f]{40}' || fail "expected a whole commit of main"
     object=$ref ;;
esac
commit=$(git rev-parse --verify --quiet "$object^{commit}") || fail "there's no tag or commit $ref here"
git merge-base --is-ancestor "$commit" refs/remotes/origin/main || fail "$ref isn't on main, so nothing is built from it"
echo "$commit"
