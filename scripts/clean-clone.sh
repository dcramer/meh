#!/bin/sh

set -eu
cd "$(dirname "$0")/.."
repo=$PWD

work=$(mktemp -d "${TMPDIR:-/var/tmp}/meh-clean.XXXXXX")
trap 'rm -rf "$work"' EXIT
trap 'exit 1' INT TERM

echo "testing $(git log -1 --format='%h %s')"
[ -z "$(git status --porcelain)" ] || echo "without what isn't committed yet"
git clone --quiet "file://$repo" "$work/meh"
mkdir "$work/home"
git -C "$work/meh" update-ref refs/remotes/origin/main HEAD
git -C "$work/meh" tag -f "v$(scripts/version.sh --name)" > /dev/null

folder_of() { dirname "$(command -v "$1")"; }
cd "$work/meh"
"$repo/scripts/keep-log.sh" clean env -i \
  HOME="$work/home" \
  PATH="$(folder_of rustup):$(folder_of node):$(folder_of cargo-nextest):$(folder_of cmake):/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin" \
  RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}" \
  CARGO_TERM_COLOR=always CI=true GIT_CONFIG_NOSYSTEM=1 LANG=C.UTF-8 \
  scripts/release-check.sh < /dev/null
