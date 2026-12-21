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

mbx=2.5.1
sentry=4.8.0
missing=''
ok() { printf '  ok       %s\n' "$*"; }
lacks() { printf '  missing  %s\n' "$*"; missing=yes; }
has() { command -v "$1" > /dev/null 2>&1; }
get() {
  [ -z "$check" ] || return 0
  printf '\n> %s\n' "$*"
  "$@"
}

is_at_least() {
  printf '%s\n' "$1" "$2" | sort -C -V
}
get_sentry() {
  has sentry || { get npm install --global "sentry@$sentry"; return; }
  folder=$(dirname "$(command -v sentry)")
  if [ "$folder" = "$(npm prefix --global)/bin" ]; then
    get npm install --global "sentry@$sentry"
  else
    get env SENTRY_INSTALL_DIR="$folder" sh -c 'curl -fsSL https://cli.sentry.dev/install | sh -s -- --version "$1" --no-modify-path --no-completions --no-agent-skills' sh "$sentry"
  fi
}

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
    if has cmake; then
      ok 'CMake'
    else
      lacks 'CMake, for speech to text'
      ! has brew || get brew install cmake
    fi
    ;;
  *) echo 'meh is built on Linux or macOS. On Windows, run this in WSL' >&2; exit 1 ;;
esac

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
if [ -z "$web" ]; then
  :
elif has cargo-deny; then
  ok 'cargo-deny'
else
  lacks 'cargo-deny'
  ! has cargo || get cargo install --locked cargo-deny
fi
if [ -z "$web" ]; then
  :
elif has cargo-nextest; then
  ok 'cargo-nextest'
else
  lacks 'cargo-nextest'
  ! has cargo || get cargo install --locked cargo-nextest
fi
if [ -z "$web" ]; then
  :
elif scripts/zig.sh > /dev/null; then
  ok 'Zig, for mehd on every kind of device'
else
  lacks 'Zig and cargo-zigbuild, for mehd on every kind of device'
  ! has cargo || get scripts/zig.sh --install
fi
if [ -z "$web" ] || [ "$(uname -s)" != Linux ]; then
  :
elif scripts/rcodesign.sh > /dev/null; then
  ok 'rcodesign, to sign mehd for a Mac'
else
  lacks 'rcodesign, to sign mehd for a Mac'
  get scripts/rcodesign.sh --install
fi
if [ -n "$web" ]; then
  if has mbx && is_at_least "$mbx" "$(mbx --version | awk '{ print $2 }')"; then
    ok "$(mbx --version)"
  else
    lacks "mbx $mbx, which shares what's compiled between worktrees"
    ! has cargo || get cargo install --locked "mbx@$mbx"
  fi
  if has mbx; then
    shim=$(mbx doctor 2> /dev/null | sed -n 's/^ *\([a-z]*\) *setup  *\(.*\)/\1 \2/p')
    case "$shim" in
      'ok '*) ok 'cargo runs through mbx' ;;
      *)
        lacks "cargo through mbx: ${shim#* }"
        get mbx setup
        ;;
    esac
  fi
fi

node=$(cat .node-version)
[ -z "$web" ] || echo 'Node'
if [ -z "$web" ]; then
  :
elif has node && [ "$(node -p 'process.versions.node.split(".")[0]')" = "${node%%.*}" ]; then
  ok "$(node --version)"
  for folder in web/conversation web/site; do
    if lacking=$(node scripts/packages-to-install.mjs "$folder") && [ -z "$lacking" ]; then
      ok "$folder"
    else
      lacks "$folder's packages"
      get scripts/packages.sh "$folder"
    fi
  done
  if has sentry && is_at_least "$sentry" "$(sentry --version)"; then
    ok "sentry $(sentry --version), for ./dev trace"
  else
    lacks "sentry $sentry, for ./dev trace"
    get_sentry
  fi
else
  lacks "Node ${node%%.*}, for the app and the web pages. Get it from https://nodejs.org, then run this again"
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
