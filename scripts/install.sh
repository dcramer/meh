#!/bin/sh
# Installs mehd for your user, then sets this computer up.
#
#   curl -fsSL https://meh.tools/install | sh -s -- --gateway --code K7Q4M2
#   curl -fsSL https://meh.tools/install | sh -s -- --join 192.168.1.24 --code K7Q4M2
#
# With neither, it only installs, or updates what's here. It never uses sudo, and puts
# nothing outside your home folder. Every download is checked against a list signed with
# meh's key.

set -eu

# scripts/release.sh puts the key in.
KEY='@KEY@'
RELEASES="${MEH_RELEASES:-https://meh.tools/releases}"
BIN="${MEH_BIN:-$HOME/.local/bin}"

say() { printf 'meh: %s\n' "$*"; }
fail() { printf 'meh: %s\n' "$*" >&2; exit 1; }
get() { curl -fsSL --proto-redir '=https' --retry 2 -o "$2" "$1" || fail "couldn't download $1"; }

# All of it is in here, so half a download of this script does nothing.
main() {
  action=''
  address=''
  code=''
  while [ $# -gt 0 ]; do
    case "$1" in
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
  [ "$(id -u)" != 0 ] || fail "run this as yourself, not root. Agents get the same rights as the user they run as"
  need curl
  need openssl
  need git

  folder=$(mktemp -d)
  trap 'rm -rf "$folder"' EXIT
  trap 'exit 1' INT TERM

  get "$RELEASES/latest" "$folder/latest"
  version=$(tr -d '[:space:]' < "$folder/latest")
  case "$version" in
    '' | *[!0-9.]*) fail "couldn't tell what the latest version is" ;;
  esac
  file="mehd-$system-$chip"
  say "downloading mehd $version for $name $shown"
  get "$RELEASES/$version/release.txt" "$folder/release.txt"
  get "$RELEASES/$version/release.txt.sig" "$folder/release.txt.sig"
  get "$RELEASES/$version/$file" "$folder/mehd"

  printf -- '-----BEGIN PUBLIC KEY-----\n%s\n-----END PUBLIC KEY-----\n' "$KEY" | fold -w 64 > "$folder/key.pem"
  openssl dgst -sha256 -verify "$folder/key.pem" -signature "$folder/release.txt.sig" \
    "$folder/release.txt" > /dev/null 2>&1 || fail "the signature is wrong, so nothing was installed"
  # The list says which version it's for, so an old one can't pass for the latest.
  [ "$(head -n 1 "$folder/release.txt")" = "mehd $version" ] || fail "the release isn't $version, so nothing was installed"
  expected=$(awk -v file="$file" '$2 == file { print $1 }' "$folder/release.txt")
  [ -n "$expected" ] || fail "there's no mehd $version for $name $shown"
  [ "$(checksum "$folder/mehd")" = "$expected" ] || fail "the download is damaged, so nothing was installed"
  say 'signature ok'

  mkdir -p "$BIN"
  chmod 755 "$folder/mehd"
  # A rename, because a program that's running can't be written to.
  cp "$folder/mehd" "$BIN/mehd.new"
  mv -f "$BIN/mehd.new" "$BIN/mehd"
  ln -sf mehd "$BIN/meh"
  case ":$PATH:" in
    *":$BIN:"*) ;;
    *) say "to type meh in a terminal, add $BIN to your PATH" ;;
  esac

  case "$action" in
    gateway) set -- gateway ;;
    join) set -- join "$address" ;;
    *)
      # Set up before, so it carries on as the new version.
      if "$BIN/meh" start 2> /dev/null; then return; fi
      say "installed. Next, run: meh gateway, or meh join <address>"
      return
      ;;
  esac
  [ -z "$code" ] || set -- "$@" --code "$code"
  "$BIN/meh" "$@"
}

# Says how to get it, and leaves installing it to you.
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

checksum() {
  if command -v sha256sum > /dev/null 2>&1; then
    sha256sum "$1" | cut -d ' ' -f 1
  else
    shasum -a 256 "$1" | cut -d ' ' -f 1
  fi
}

main "$@"
