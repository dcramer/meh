#!/bin/sh

set -eu
cd "$(dirname "$0")/.."

fail() { echo "$*" >&2; exit 1; }

package=${1:-}
applications=${2:-/Applications}
[ -e "$package" ] || fail "say which package to install"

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
  hdiutil attach -nobrowse -readonly -mountpoint "$disk" "$package" > /dev/null
  next=$applications/.meh-next.app old=$applications/.meh-old.app
  rm -rf "$next" "$old"
  ditto "$disk/meh.app" "$next"
  [ ! -e "$applications/meh.app" ] || mv "$applications/meh.app" "$old"
  mv "$next" "$applications/meh.app"
  rm -rf "$old"
  echo "installed $applications/meh.app"
}

is_running() {
  pid=$(cat "$home/run/mehd.pid" 2> /dev/null) || return 1
  case "$(ps -p "$pid" -o comm= 2> /dev/null)" in mehd | */mehd) ;; *) return 1 ;; esac
}

is_a_stopped_gateway() {
  role=$(sed -n 's/^    "role": *"\([a-z]*\)".*/\1/p' "$home/meh.json" 2> /dev/null) || return 1
  [ "$role" = gateway ] && ! is_running
}

put_here() {
  mkdir -p "$bin"
  old=''
  [ ! -f "$bin/mehd" ] || { old=$bin/mehd.old && cp -p "$bin/mehd" "$old"; }
  cp "$1/mehd-$(scripts/kind.sh)" "$bin/mehd.new"
  chmod 755 "$bin/mehd.new"
  mv -f "$bin/mehd.new" "$bin/mehd"
  ln -sf mehd "$bin/meh"
  why=$(scripts/as-your-shell.sh "$bin/meh" start 2>&1) && started=0 || started=$?
  if [ "$started" != 0 ] && [ "$started" != "$not_set_up" ]; then
    [ -z "$old" ] || mv -f "$old" "$bin/mehd"
    fail "$why${old:+
The mehd you had is back}"
  fi
  [ -z "$old" ] || rm "$old"
  [ "$started" = 0 ] ||
    echo "installed $bin/meh. Next, open the app, or run: meh setup gateway, or meh setup join <address>"
}

on_all_devices() {
  [ "$(id -u)" != 0 ] || fail "run this as yourself, not root. Agents have the same permissions as the user they run as"
  home=${MEH_HOME:-$HOME/.meh} bin=$HOME/.local/bin not_set_up=8
  ! is_a_stopped_gateway || put_here "$1"
  scripts/mehd-here.sh "$1/mehd-$(scripts/kind.sh)" > /dev/null 2>&1 || true
  gave=0
  scripts/give.sh "$1" || gave=$?
  case "$gave" in
    0) ;;
    "$not_set_up") put_here "$1" ;;
    *) fail "so not every device has the new mehd" ;;
  esac
}

if [ -f "$package/release.txt" ]; then
  on_all_devices "$package"
  exit
fi

case "$(basename "$package")" in
  meh-linux-*.tar.gz) from_a_release_of_its_own ;;
  meh-mac-*.dmg) into_applications ;;
  meh-windows-*.exe) scripts/windows.sh --install "$package" ;;
  *) fail "$package isn't a package of the app or a folder with mehd" ;;
esac
