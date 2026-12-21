#!/bin/sh

set -eu
cd "$(dirname "$0")/.."

fail() { echo "$*" >&2; exit 1; }

package=${1:-}
applications=${2:-/Applications}
[ -f "$package" ] || fail "say which package to install"

isnt_open() {
  ps -axo args= | while read -r running; do
    case "$running" in "$1" | "$1 "*) exit 1 ;; esac
  done || fail "meh is open, and would keep running the old one. Quit it, also from the $2, and run this again. Your threads keep running"
}

from_a_release_of_its_own() {
  isnt_open "$HOME/.local/lib/meh/meh-app" tray
  release=$(mktemp -d)
  trap 'rm -rf "$release"' EXIT
  trap 'exit 1' INT TERM HUP
  openssl ecparam -name prime256v1 -genkey -noout -out "$release/key.pem"
  scripts/release.sh "$release/key.pem" "$release" "$package" > /dev/null
  said=$(MEH_RELEASES="file://$release" sh "$release/install" --app 2>&1) || fail "$said"
  echo "$said" | sed '/^meh: downloading /d; /^meh: signature ok$/d'
}

into_applications() {
  isnt_open "$applications/meh.app/Contents/MacOS/meh-app" 'menu bar'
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
  echo "installed $applications/meh.app. Open it, and it gives your devices their new mehd"
}

is_running() {
  pid=$(cat "${MEH_HOME:-$HOME/.meh}/run/mehd.pid" 2> /dev/null) || return 1
  case "$(ps -p "$pid" -o comm= 2> /dev/null)" in mehd | */mehd) ;; *) return 1 ;; esac
}

as_mehd() {
  [ "$(id -u)" != 0 ] || fail "run this as yourself, not root. Agents get the same rights as the user they run as"
  built=$(mktemp -d)
  trap 'rm -rf "$built"' EXIT
  trap 'exit 1' INT TERM HUP
  install -m 755 "$package" "$built/mehd"
  ln -s mehd "$built/meh"
  if is_running; then
    "$built/meh" update --from "$built/mehd" ||
      fail "the mehd that runs here didn't take it. To replace it anyway, which stops what's running: meh stop, then this again"
    return
  fi
  bin=$HOME/.local/bin
  mkdir -p "$bin"
  cp "$built/mehd" "$bin/mehd.new"
  mv -f "$bin/mehd.new" "$bin/mehd"
  ln -sf mehd "$bin/meh"
  mkdir -p "${MEH_HOME:-$HOME/.meh}"
  : > "${MEH_HOME:-$HOME/.meh}/takes-own-builds"
  not_set_up=8
  if "$bin/meh" start 2> "$built/why"; then return; else started=$?; fi
  [ "$started" = "$not_set_up" ] || fail "$(cat "$built/why")"
  echo "installed $bin/meh. Next, open the app, or run: meh setup gateway, or meh setup join <address>"
}

case "$(basename "$package")" in
  mehd-*) as_mehd ;;
  meh-linux-*.tar.gz) from_a_release_of_its_own ;;
  meh-mac-*.dmg) into_applications ;;
  meh-windows-*.exe) scripts/windows.sh --install "$package" ;;
  *) fail "$package isn't mehd or a package of the app" ;;
esac
