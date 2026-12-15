#!/bin/sh
# The Windows app, built on Linux. ./dev calls this. In WSL it can also run it, on your
# Windows desktop:
#
#   scripts/windows.sh [--release] [-- <for the app>]     build it and run it
#   scripts/windows.sh --only-build [--release]
#   scripts/windows.sh --shaders                          after updating GPUI, from WSL
#
# It ends up in target/windows: meh-app.exe, and a DLL that has to stay next to it.

set -eu
cd "$(dirname "$0")/.."
TARGET=x86_64-pc-windows-gnu
SHADERS=crates/meh-app/windows/shaders
# Only WSL has this command, and knows where it put the Windows disk.
SYSTEM32=$(wslpath 'C:\Windows\System32' 2> /dev/null || true)

fail() { echo "$*" >&2; exit 1; }
powershell() { "$SYSTEM32/WindowsPowerShell/v1.0/powershell.exe" -NoProfile -NonInteractive "$@" < /dev/null | tr -d '\r'; }

# GPUI's own, wherever Cargo put it.
shaders_source() {
  cargo metadata --format-version 1 --locked --filter-platform "$TARGET" |
    grep -o '"manifest_path":"[^"]*/gpui_renderer_d3d11-[^"/]*/Cargo.toml"' |
    sed 's|.*:"\(.*\)/Cargo.toml"|\1/src/shaders.hlsl|'
}
checksum() { sha256sum "$1" | cut -d ' ' -f 1; }

if [ "${1:-}" = --shaders ]; then
  [ -d "$SYSTEM32" ] || fail "this needs Windows' own compiler, so run it in WSL"
  source=$(shaders_source)
  # Windows can't read every Linux folder by name, but it can read this one.
  powershell -ExecutionPolicy Bypass -File "$(wslpath -w scripts/windows-shaders.ps1)" \
    "$(wslpath -w "$source")" "$(wslpath -w "$SHADERS")"
  checksum "$source" > "$SHADERS/source.sha256"
  exit
fi

run=yes
profile=debug
while [ $# -gt 0 ]; do
  case "$1" in
    --only-build) run='' ;;
    --release) profile=release ;;
    --) shift; break ;;
    *) fail "don't know $1" ;;
  esac
  shift
done

rustup target list --installed | grep -qx "$TARGET" || fail "Rust can't build for Windows yet. Run: ./dev setup"
command -v x86_64-w64-mingw32-gcc > /dev/null || fail "this needs a C compiler for Windows. Run: ./dev setup"
[ "$(checksum "$(shaders_source)")" = "$(cat "$SHADERS/source.sha256")" ] ||
  fail "GPUI's shaders have changed. In WSL, run: scripts/windows.sh --shaders"

if [ "$profile" = release ]; then
  cargo build --locked -p meh-app --target "$TARGET" --release
else
  cargo build --locked -p meh-app --target "$TARGET"
fi

target=$(cargo metadata --format-version 1 --locked --no-deps | sed 's/.*"target_directory":"\([^"]*\)".*/\1/')
built="$target/$TARGET/$profile"
mkdir -p "$target/windows"
cp "$built/meh-app.exe" "$target/windows/"
cp "$(find "$built/build" -path '*/x64/WebView2Loader.dll' | head -n 1)" "$target/windows/"
echo "built $target/windows/meh-app.exe"
[ -n "$run" ] || exit 0

[ -d "$SYSTEM32" ] || fail "to run it, copy that folder to a Windows PC"
# So picking this WSL system in the app uses the mehd you're working on. Or name another.
if [ -z "${MEHD:-}" ]; then
  cargo build --locked -p mehd
  export MEHD="$target/debug/mehd"
fi
# Windows won't run a program from here as well as from its own disk.
folder=$(wslpath "$(cd "$SYSTEM32" && powershell -Command '[Environment]::GetFolderPath("LocalApplicationData")')")/meh-dev
mkdir -p "$folder"
cp "$target/windows/WebView2Loader.dll" "$folder/" 2> /dev/null || true
tries=0
until cp "$target/windows/meh-app.exe" "$folder/" 2> /dev/null; do
  # Windows holds on to a program for a moment after it ends.
  tries=$((tries + 1))
  [ "$tries" -lt 20 ] || fail "couldn't replace meh-app.exe in $folder. Close meh on Windows, then run this again"
  sleep 0.5
done
export WSLENV="MEHD:MEH_APP_HOME/p:MEH_HOME:RUST_LOG:RUST_BACKTRACE:${WSLENV:-}"
cd "$folder"
exec ./meh-app.exe "$@"
