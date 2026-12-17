#!/bin/sh

set -eu
cd "$(dirname "$0")/.."

fail() { echo "$*" >&2; exit 1; }

package=${1:-}
applications=${2:-/Applications}
[ -f "$package" ] || fail "say which package to install"

from_a_release_of_its_own() {
  release=$(mktemp -d)
  trap 'rm -rf "$release"' EXIT
  trap 'exit 1' INT TERM HUP
  openssl ecparam -name prime256v1 -genkey -noout -out "$release/key.pem"
  scripts/release.sh "$release/key.pem" "$release" "$package" > /dev/null
  MEH_RELEASES="file://$release" sh "$release/install" --app
}

into_applications() {
  disk=$(mktemp -d)
  trap 'hdiutil detach -quiet "$disk" 2> /dev/null || true; rmdir "$disk"' EXIT
  trap 'exit 1' INT TERM HUP
  hdiutil attach -quiet -nobrowse -readonly -mountpoint "$disk" "$package"
  next=$applications/.meh-next.app old=$applications/.meh-old.app
  rm -rf "$next" "$old"
  ditto "$disk/meh.app" "$next"
  [ ! -e "$applications/meh.app" ] || mv "$applications/meh.app" "$old"
  mv "$next" "$applications/meh.app"
  rm -rf "$old"
  echo "installed $applications/meh.app"
}

case "$(basename "$package")" in
  meh-linux-*.tar.gz) from_a_release_of_its_own ;;
  meh-mac-*.dmg) into_applications ;;
  meh-windows-*.exe) scripts/windows.sh --install "$package" ;;
  *) fail "$package isn't a package of the app" ;;
esac
