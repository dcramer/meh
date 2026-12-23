#!/bin/sh

set -eu
cd "$(dirname "$0")/.."

check=''
web=yes
for option in "$@"; do
  case "$option" in
    --check) check=yes ;;
    --build) web='' ;;
    *) echo "don't know $option. There's --check and --build" >&2; exit 1 ;;
  esac
done

missing=''
ok() { printf '  ok       %s\n' "$*"; }
lacks() { printf '  missing  %s\n' "$*"; missing=yes; }
has() { command -v "$1" > /dev/null 2>&1; }
get() {
  [ -z "$check" ] || return 0
  printf '\n> %s\n' "$*"
  "$@"
}

[ -z "$web" ] || has mise || { echo 'Install mise first, then run this again: https://mise.jdx.dev/installing-mise.html' >&2; exit 1; }

echo 'System'
case "$(uname -s)" in
  Linux)
    packages='build-essential ca-certificates clang cmake curl git openssl pkg-config
      libasound2-dev libgtk-3-dev libwayland-dev libwebkit2gtk-4.1-dev libx11-xcb-dev libxkbcommon-dev
      libxkbcommon-x11-dev gcc-mingw-w64-x86-64 g++-mingw-w64-x86-64 nsis
      iproute2 mesa-vulkan-drivers unzip xdotool xvfb'
    if has apt-get; then
      need=''
      for package in $packages; do
        [ "$(dpkg-query -W -f '${Status}' "$package" 2> /dev/null)" = 'install ok installed' ] ||
          need="$need $package"
      done
      if [ -n "$need" ]; then
        lacks "packages:$need"
        get sudo apt-get update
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
    if xcrun --find metal > /dev/null 2>&1; then
      ok 'Xcode'
    else
      lacks 'Xcode, from the App Store. Open it once after installing it'
    fi
    ;;
  *) echo 'meh is built on Linux or macOS. On Windows, run this in WSL' >&2; exit 1 ;;
esac

if [ -z "$web" ]; then
  echo 'Rust'
  rust=$(sed -n 's/^channel = "\(.*\)"/\1/p' rust-toolchain.toml)
  if ! has rustup; then
    lacks 'rustup. Get it from https://rustup.rs, then run this again'
  elif version=$(RUSTUP_AUTO_INSTALL=0 rustc --version 2> /dev/null); then
    ok "$version"
  else
    lacks "Rust $rust"
    get rustup toolchain install --no-self-update
  fi
else
  echo 'Tools'
  if mise install --dry-run-code > /dev/null 2>&1; then
    ok 'what mise.toml lists'
  else
    lacks 'what mise.toml lists'
    get mise install
  fi
fi

if [ -n "$web" ]; then
  echo 'Web pages'
  for folder in web/conversation web/site; do
    if lacking=$(MISE_EXEC_AUTO_INSTALL=0 mise exec -- node scripts/packages-to-install.mjs "$folder" 2> /dev/null) && [ -z "$lacking" ]; then
      ok "$folder"
    else
      lacks "$folder's packages"
      get mise exec -- scripts/packages.sh "$folder"
    fi
  done
fi

if [ -n "$web" ] && git rev-parse --git-dir > /dev/null 2>&1; then
  echo 'Git'
  if [ "$(git config core.hooksPath)" = .githooks ]; then
    ok 'checks before each commit'
  else
    lacks 'checks before each commit'
    get git config core.hooksPath .githooks
  fi
fi

echo
if [ -n "$check" ]; then
  [ -z "$missing" ] || { echo 'To install what it can, run: ./dev setup'; exit 1; }
elif [ -n "$missing" ]; then
  exec "$0" --check "$@"
fi
echo 'Ready. CONTRIBUTING.md says what to run next.'
