#!/bin/sh

set -eu
cd "$(dirname "$0")/.."

fail() { echo "$*" >&2; exit 1; }
usage() {
  fail "./dev release mac <folder>          on a Mac: every mehd and both Mac apps, signed, into an empty folder
./dev release apps <folder>         with Docker: the Linux app, and on x64 the Windows app, from those mehds
./dev release draft <folder> <key>  sign what's in the folder and make a draft of it on GitHub"
}

step=${1:-}
to=${2:-}
case "$step-$#" in mac-2 | apps-2 | draft-3) ;; *) usage ;; esac

version=$(scripts/version.sh)
case "$version" in *.changed) fail "commit first. A release is built from a commit" ;; esac
MEH_VERSION=$version
export MEH_VERSION
build="$version $(git rev-parse HEAD)"
is_release() { case "$version" in *-dev.*) return 1 ;; esac; }

. scripts/built-in.sh
MEH_RELEASE_KEYS=${MEH_RELEASE_KEYS:-$(gh variable get MEH_RELEASE_KEYS)}
export MEH_RELEASE_KEYS
scripts/release.sh --check "$MEH_RELEASE_KEYS"
scripts/release.sh --built-in "$MEH_SENTRY_DSN" "$MEH_GITHUB_APP" "$MEH_SENTRY_APP"

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
trap 'exit 1' INT TERM

is_of_this_commit() {
  [ -f "$to/build" ] || fail "$to has no finished Mac build. A release starts on a Mac: ./dev release mac"
  [ "$(cat "$to/build")" = "$build" ] || fail "$to is of $(cat "$to/build"), but this is $build"
}
send_symbols() {
  is_release && [ "$MEH_SENTRY_DSN" != none ] || return 0
  SENTRY_ORG=meh-21 SENTRY_PROJECT=meh scripts/upload-symbols.sh "$1" ||
    fail "Sentry didn't get the debug files, but what was built is fine. Sign in with: npx sentry@4.8.0 auth login. Then run:
SENTRY_ORG=meh-21 SENTRY_PROJECT=meh scripts/upload-symbols.sh $1"
}

case "$step" in
  mac)
    [ "$(uname -s)-$(uname -m)" = Darwin-arm64 ] || fail "this needs a Mac with Apple silicon"
    mkdir -p "$to"
    [ -z "$(ls -A "$to")" ] || fail "$to isn't empty"
    . scripts/mac-identity.sh
    mac_identity_load "$work"
    scripts/mac-check.sh
    rm -rf target/symbols
    for kind in linux-x64 linux-arm64 darwin-x64 darwin-arm64; do scripts/mehd.sh --release "$to" "$kind"; done
    for chip in arm64 x64; do scripts/package.sh "$to/mehd-darwin-$chip" "$to"; done
    echo "$build" > "$to/build"
    send_symbols target/symbols
    echo "$to is ready for ./dev release apps, on a computer with Docker"
    ;;
  apps)
    is_of_this_commit
    git clone --quiet "file://$PWD" "$work/meh"
    chip=$(uname -m | sed 's/x86_64/x64/; s/aarch64/arm64/')
    rm -rf target/in-ubuntu/*/symbols
    scripts/in-ubuntu.sh 22.04 "$work/meh" "$to" scripts/package.sh "/out/mehd-linux-$chip" /out
    send_symbols target/in-ubuntu/22.04/symbols
    [ "$chip" = x64 ] || exit 0
    scripts/in-ubuntu.sh 24.04 "$work/meh" "$to" scripts/package.sh --windows /out/mehd-linux-x64 /out
    send_symbols target/in-ubuntu/24.04/symbols
    ;;
  draft)
    is_release || fail "this is $version, and a release is the commit with the tag v${version%%-*}"
    is_of_this_commit
    pushed=$(git ls-remote origin "refs/tags/v$version" "refs/tags/v$version^{}" | tail -n 1 | cut -f 1)
    [ "$pushed" = "$(git rev-parse HEAD)" ] || fail "push the tag first: git push origin v$version"
    for file in meh-mac-arm64.dmg meh-mac-x64.dmg meh-windows-x64.exe meh-linux-x64.tar.gz; do
      [ -f "$to/$file" ] || fail "there's no $to/$file"
    done
    [ -f "$to/meh-linux-arm64.tar.gz" ] || echo "without the Linux app for ARM, which ./dev release apps makes on an ARM computer"
    set -- "$3"
    for file in "$to"/mehd-* "$to"/meh-*; do set -- "$@" "$file"; done
    scripts/draft.sh "$@"
    ;;
esac
