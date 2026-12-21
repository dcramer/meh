#!/bin/sh

set -eu
cd "$(dirname "$0")/.."

fail() { echo "$*" >&2; exit 1; }

[ $# -ge 2 ] || fail 'say which key signs the release, and what is in it'
key=$1
shift
version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' Cargo.toml)
scripts/release.sh --check "${MEH_RELEASE_KEYS:-}" "$key"
! gh release view "v$version" > /dev/null 2>&1 || fail "GitHub already has a release or a draft of $version"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
trap 'exit 1' INT TERM
scripts/release.sh "$key" "$work" "$@"
gh release create "v$version" --verify-tag --draft --title "meh $version" --generate-notes "$work/install" "$work/$version"/*
