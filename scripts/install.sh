#!/bin/sh

set -eu

KEY='@KEY@'
RELEASES="${MEH_RELEASES:-https://meh.tools/releases}"
BIN="${MEH_BIN:-$HOME/.local/bin}"
APP="$HOME/.local/lib/meh"
MENU="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
NOT_SET_UP=8

say() { printf 'meh: %s\n' "$*"; }
fail() { printf 'meh: %s\n' "$*" >&2; exit 1; }
get() { curl -fsSL --proto-redir '=https' --retry 2 -o "$2" "$1" || fail "couldn't download $1"; }

download() {
  if ! follow "$1" "$3" "$folder/about" content-length -fsSL --proto-redir '=https' --retry 2 "$2" 2> "$folder/why"; then
    broke "$1"
    cat "$folder/why" >&2
    fail "couldn't download $2"
  fi
}

shows=''
[ ! -t 1 ] || case "${TERM:-dumb}" in dumb | linux) ;; *) shows=yes ;; esac
getting=''

mark() {
  turn=$(((${turn:-0} + 1) % 10))
  case $turn in
    0) printf '⠋' ;; 1) printf '⠙' ;; 2) printf '⠹' ;; 3) printf '⠸' ;; 4) printf '⠼' ;;
    5) printf '⠴' ;; 6) printf '⠦' ;; 7) printf '⠧' ;; 8) printf '⠇' ;; 9) printf '⠏' ;;
  esac
}

bar() {
  at=0
  printf '\n  '
  while [ "$at" -lt 28 ]; do
    if [ $((at * 100)) -lt $(($1 * 28)) ]; then printf '━'; else printf '─'; fi
    at=$((at + 1))
  done
  printf '  %s%%\033[K\033[1A' "$1"
}

arrived() {
  [ -f "$1" ] && [ -f "$2" ] || return 0
  total=$(tr -d '\r' < "$2" | tr '[:upper:]' '[:lower:]' | sed -n "s/^$3: *\([0-9][0-9]*\)\$/\1/p" | tail -n 1)
  [ "${total:-0}" -gt 0 ] || return 0
  part=$(($(wc -c < "$1") * 100 / total))
  [ "$part" -le 100 ] || part=100
  echo "$part"
}

follow() {
  label=$1 to=$2 headers=$3 size=$4
  shift 4
  curl -D "$headers" -o "$to" "$@" &
  getting=$!
  part=''
  while [ -n "$shows" ] && kill -0 "$getting" 2> /dev/null; do
    part=$(arrived "$to" "$headers" "$size")
    printf '\r'
    mark
    printf ' Downloading %s\033[K' "$label"
    [ -z "$part" ] || bar "$part"
    sleep 0.1
  done
  came=0
  wait "$getting" || came=$?
  getting=''
  [ -z "$shows" ] || printf '\r\033[J'
  return "$came"
}

stop() {
  [ -n "$getting" ] || return 0
  kill "$getting" 2> /dev/null || :
  [ -z "$shows" ] || printf '\r\033[J'
}

got() { [ -z "$shows" ] || printf '\033[32m✓\033[0m %s\n' "$1"; }

broke() { [ -z "$shows" ] || printf '\033[31m✗\033[0m Downloading %s%s\n' "$1" "${part:+  stopped at $part%}"; }

main() {
  action=''
  address=''
  code=''
  while [ $# -gt 0 ]; do
    case "$1" in
      --app) action=app ;;
      --gateway) action=gateway ;;
      --join) action=join; address="${2:-}"; [ $# -gt 1 ] && shift ;;
      --code) code="${2:-}"; [ $# -gt 1 ] && shift ;;
      *) fail "don't know $1" ;;
    esac
    shift
  done
  [ "$action" != join ] || [ -n "$address" ] || fail "--join needs the gateway's address"

  case "$(uname -s)" in
    Linux) system=linux; name=Linux ;;
    Darwin) system=darwin; name=macOS ;;
    *) fail "mehd runs on Linux and macOS. On Windows, run this inside WSL" ;;
  esac
  case "$(uname -m)" in
    x86_64 | amd64) chip=x64; shown=x86_64 ;;
    arm64 | aarch64) chip=arm64; shown=arm64 ;;
    *) fail "there's no mehd for $(uname -m)" ;;
  esac
  [ "$action$system" != appdarwin ] || fail "on a Mac, get the app from https://meh.tools"
  [ "$(id -u)" != 0 ] || fail "run this as yourself, not root. Agents have the same permissions as the user they run as"
  need curl
  need openssl
  need git
  [ "$action" != app ] || need tar

  folder=$(mktemp -d)
  trap 'stop; rm -rf "$folder"' EXIT
  trap 'exit 1' HUP INT TERM

  printf -- '-----BEGIN PUBLIC KEY-----\n%s\n-----END PUBLIC KEY-----\n' "$KEY" | fold -w 64 > "$folder/key.pem"
  get "$RELEASES/notice" "$folder/notice"
  sed '$d' "$folder/notice" > "$folder/said"
  sed -n '$s/^signed //p' "$folder/notice" | openssl base64 -d -A > "$folder/said.sig"
  is_signed "$folder/said" "$folder/said.sig" || fail "couldn't tell which version is on offer, so nothing was installed"
  version=$(sed -n '1{/^meh notice /!q;}; s/^version //p' "$folder/said")
  case "$version" in
    '' | *[!0-9.]*) fail "couldn't tell which version is on offer, so nothing was installed" ;;
  esac
  what=mehd
  file="mehd-$system-$chip"
  if [ "$action" = app ]; then
    what='the app'
    file="meh-$system-$chip.tar.gz"
  fi
  [ -n "$shows" ] || say "downloading $what $version for $name $shown"
  get "$RELEASES/$version/release.txt" "$folder/release.txt"
  get "$RELEASES/$version/release.txt.sig" "$folder/release.txt.sig"
  download "$what $version" "$RELEASES/$version/$file" "$folder/download"

  is_signed "$folder/release.txt" "$folder/release.txt.sig" || fail "the signature is wrong, so nothing was installed"
  [ "$(head -n 1 "$folder/release.txt")" = "mehd $version" ] || fail "the release isn't $version, so nothing was installed"
  expected=$(awk -v file="$file" '$2 == file { print $1 }' "$folder/release.txt")
  [ -n "$expected" ] || fail "$what $version isn't made for $name $shown"
  [ "$(checksum "$folder/download")" = "$expected" ] || fail "the download is damaged, so nothing was installed"
  if [ -n "$shows" ]; then got "Downloaded $what $version"; else say 'signature ok'; fi
  if [ "$action" = app ]; then
    place_app
    return
  fi

  mkdir -p "$BIN"
  has=$("$BIN/mehd" --version 2> /dev/null | sed 's/.* //') || has=''
  if [ -n "$has" ] && is_newer "$has" "$version"; then
    say "mehd $has is already here and newer, so it stays"
  else
    chmod 755 "$folder/download"
    cp "$folder/download" "$BIN/mehd.new"
    if ! said=$("$BIN/mehd.new" --version 2>&1); then
      rm -f "$BIN/mehd.new"
      fail "mehd doesn't run here: $said"
    fi
    mv -f "$BIN/mehd.new" "$BIN/mehd"
    rm -f "${MEH_HOME:-$HOME/.meh}/takes-own-builds"
  fi
  ln -sf mehd "$BIN/meh"
  case ":$PATH:" in
    *":$BIN:"*) ;;
    *) say "to type meh in a terminal, add $BIN to your PATH" ;;
  esac

  case "$action" in
    gateway) set -- setup gateway ;;
    join) set -- setup join "$address" ;;
    *)
      if "$BIN/meh" start 2> "$folder/why"; then return; else started=$?; fi
      if [ "$started" != "$NOT_SET_UP" ]; then
        cat "$folder/why" >&2
        exit 1
      fi
      say "installed. Next, run: meh setup gateway, or meh setup join <address>"
      return
      ;;
  esac
  [ -z "$code" ] || set -- "$@" --code "$code"
  "$BIN/meh" "$@"
}

place_app() {
  rm -rf "$APP.new" "$APP.old"
  mkdir -p "$APP.new" "$MENU"
  tar -xzf "$folder/download" --strip-components=1 --no-same-owner -C "$APP.new" || fail "couldn't unpack the app"
  [ -x "$APP.new/meh-app" ] || fail "the download has no app in it"
  [ ! -e "$APP" ] || mv "$APP" "$APP.old"
  mv "$APP.new" "$APP"
  rm -rf "$APP.old"
  cat > "$MENU/meh.desktop" << ENTRY
[Desktop Entry]
Type=Application
Name=meh
Comment=Run coding agents on your computers
Exec="$APP/meh-app"
Icon=$APP/meh.png
Categories=Development;
StartupWMClass=meh
ENTRY
  missing=$(ldd "$APP/meh-app" 2> /dev/null | sed -n 's/^[[:space:]]*\(.*\) => not found$/\1/p')
  if [ -n "$missing" ]; then
    say "installed, but it can't open until your system has:"
    printf '%s\n' "$missing" | sed 's/^/  /'
    say "https://meh.tools/docs/setup/ says which packages have them"
    return
  fi
  say "installed. Open meh from your applications, or run $APP/meh-app"
}

need() {
  command -v "$1" > /dev/null 2>&1 && return
  for manager in 'apt-get:sudo apt-get install' 'dnf:sudo dnf install' 'pacman:sudo pacman -S' 'apk:sudo apk add' \
    'zypper:sudo zypper install' 'brew:brew install'; do
    if command -v "${manager%%:*}" > /dev/null 2>&1; then
      fail "this needs $1. To install it, run: ${manager#*:} $1"
    fi
  done
  fail "this needs $1. Install it, then run this again"
}

ordered() { echo "$1" | sed 's/+.*//; s/-/~/'; }

is_newer() {
  one=$(ordered "$1") other=$(ordered "$2")
  [ "$one" != "$other" ] && [ "$(printf '%s\n%s\n' "$one" "$other" | sort -V | tail -n 1)" = "$one" ]
}

is_signed() {
  openssl dgst -sha256 -verify "$folder/key.pem" -signature "$2" "$1" > /dev/null 2>&1
}

checksum() {
  if command -v sha256sum > /dev/null 2>&1; then
    sha256sum "$1" | cut -d ' ' -f 1
  else
    shasum -a 256 "$1" | cut -d ' ' -f 1
  fi
}

main "$@"
