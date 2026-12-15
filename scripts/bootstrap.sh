#!/bin/sh
# Gets this computer ready for working on meh. Run it as often as you like: it only does
# what's missing.
#
#   scripts/bootstrap.sh           install it
#   scripts/bootstrap.sh --check   only say what's missing
#
# System packages need sudo, which asks for your password. Nothing else does.

set -eu
cd "$(dirname "$0")/.."

check=''
case "${1:-}" in
  '') ;;
  --check) check=yes ;;
  *) echo "don't know $1. There's only --check" >&2; exit 1 ;;
esac

missing=''
ok() { printf '  ok       %s\n' "$*"; }
lacks() { printf '  missing  %s\n' "$*"; missing=yes; }
has() { command -v "$1" > /dev/null 2>&1; }
# Do it, unless we're only looking.
get() {
  [ -z "$check" ] || return 0
  printf '\n> %s\n' "$*"
  "$@"
}

echo 'System'
case "$(uname -s)" in
  Linux)
    # The tools, the app's libraries, and the compiler for its Windows version.
    packages='build-essential ca-certificates clang cmake curl git openssl pkg-config
      libgtk-3-dev libwayland-dev libwebkit2gtk-4.1-dev libx11-xcb-dev libxkbcommon-dev
      libxkbcommon-x11-dev gcc-mingw-w64-x86-64'
    if has apt-get; then
      need=''
      for package in $packages; do
        [ "$(dpkg-query -W -f '${Status}' "$package" 2> /dev/null)" = 'install ok installed' ] ||
          need="$need $package"
      done
      if [ -n "$need" ]; then
        lacks "packages:$need"
        get sudo apt-get update
        # Each package is a word of its own.
        # shellcheck disable=SC2086
        get sudo apt-get install -y --no-install-recommends $need
      else
        ok 'packages'
      fi
    else
      echo "  look for  what your system calls these packages from Ubuntu:"
      for package in $packages; do echo "              $package"; done
    fi
    ;;
  Darwin)
    # The app's drawing code is compiled with Metal, which only comes with Xcode itself.
    if xcrun --find metal > /dev/null 2>&1; then
      ok 'Xcode'
    else
      lacks 'Xcode, from the App Store. Open it once after installing it'
    fi
    ;;
  *) echo 'meh is built on Linux or macOS. On Windows, run this in WSL' >&2; exit 1 ;;
esac

echo 'Rust'
if has rustup; then
  ok "$(rustc --version)"
  if [ "$(uname -s)" = Linux ]; then
    target=x86_64-pc-windows-gnu
    if rustup target list --installed | grep -qx "$target"; then
      ok "$target"
    else
      lacks "$target, for the Windows app"
      get rustup target add "$target"
    fi
  fi
else
  lacks 'rustup. Get it from https://rustup.rs, then run this again'
fi

echo 'Node'
if has node && [ "$(node -p 'process.versions.node.split(".")[0]')" -ge 22 ]; then
  ok "$(node --version)"
  for folder in web/conversation web/site; do
    if npm --prefix "$folder" ls > /dev/null 2>&1; then
      ok "$folder"
    else
      lacks "$folder's packages"
      get npm --prefix "$folder" ci
    fi
  done
else
  lacks 'Node 22 or newer, for the web pages. Get it from https://nodejs.org, then run this again'
fi

echo
if [ -n "$check" ]; then
  [ -z "$missing" ] || { echo 'To install what it can, run: scripts/bootstrap.sh'; exit 1; }
elif [ -n "$missing" ]; then
  # What it couldn't do itself is still missing.
  exec "$0" --check
fi
echo 'Ready. README.md says what to run next.'
