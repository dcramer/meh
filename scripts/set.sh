#!/bin/sh

set -eu
here=$(cd "$(dirname "$0")" && pwd)

fail() { echo "$*" >&2; exit 1; }

[ $# -gt 1 ] || fail 'say which folder gets the list, and which files belong to this build'
list=$1/release.txt
shift
is_for=$MEH_BUILT_FOR
[ "$is_for" != stable ] || is_for=production
[ -n "${MEH_RELEASE_KEYS:-}" ] || fail "this was built without the release keys, so no device could go back to a release from it"

{
  echo "mehd $MEH_VERSION"
  echo "build $MEH_BUILD"
  echo "commit ${MEH_COMMIT:-$(git -C "$here" rev-parse HEAD)}"
  echo "for $is_for"
  printf '%s\n' "$MEH_RELEASE_KEYS" | tr -s '[:space:]' '\n' | sed '/^$/d; s/^/key /'
  for file in "$@"; do
    name=$(basename "$file")
    case "$name" in
      mehd-linux-x64 | mehd-linux-arm64 | mehd-darwin-x64 | mehd-darwin-arm64) ;;
      meh-windows-*.exe | meh-mac-*.dmg | meh-linux-*.tar.gz) ;;
      *) fail "$name isn't a name a release has" ;;
    esac
    sum=$(cd "$(dirname "$file")" && { sha256sum "$name" 2> /dev/null || shasum -a 256 "$name"; })
    echo "$sum  $(($(wc -c < "$file")))"
  done
} > "$list.new"
mv "$list.new" "$list"
