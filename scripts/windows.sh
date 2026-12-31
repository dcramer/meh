#!/bin/sh

set -eu
cd "$(dirname "$0")/.."
TARGET=x86_64-pc-windows-gnu
export PATH="$PWD/scripts:$PATH"
SHADERS=crates/meh-app/windows/shaders
SYSTEM32=$(wslpath 'C:\Windows\System32' 2> /dev/null || true)

fail() { echo "$*" >&2; exit 1; }
powershell() { "$SYSTEM32/WindowsPowerShell/v1.0/powershell.exe" -NoProfile -NonInteractive "$@" < /dev/null | tr -d '\r'; }

shaders_source() {
  cargo metadata --format-version 1 --locked --filter-platform "$TARGET" |
    grep -o '"manifest_path":"[^"]*/gpui_renderer_d3d11-[^"/]*/Cargo.toml"' |
    sed 's|.*:"\(.*\)/Cargo.toml"|\1/src/shaders.hlsl|'
}
checksum() { sha256sum "$1" | cut -d ' ' -f 1; }
local_app_data() {
  data=$(cd "$SYSTEM32" && powershell -Command '[Environment]::GetFolderPath("LocalApplicationData")')
  [ -n "$data" ] || fail "WSL couldn't ask Windows for its folder. Try again"
  wslpath "$data"
}

if [ "${1:-}" = --shaders ]; then
  [ -d "$SYSTEM32" ] || fail "this needs Windows' own compiler, so run it in WSL"
  source=$(shaders_source)
  powershell -ExecutionPolicy Bypass -File "$(wslpath -w scripts/windows-shaders.ps1)" \
    "$(wslpath -w "$source")" "$(wslpath -w "$SHADERS")"
  checksum "$source" > "$SHADERS/source.sha256"
  exit
fi

if [ "${1:-}" = --install ]; then
  [ -d "$SYSTEM32" ] || fail "to install it, open $2 on a Windows PC"
  folder=$(local_app_data)/meh-dev
  mkdir -p "$folder"
  cp "$2" "$folder/setup.exe"
  trap 'rm -f "$folder/setup.exe"' EXIT
  echo "installing. If meh is open on Windows, quit it, also from the tray. Your threads keep running"
  (cd "$folder" && ./setup.exe /S) || fail "couldn't install it. If meh is still open on Windows, quit it, also from the tray, and run this again"
  echo "installed. Open meh from the Start menu"
  exit
fi

if [ "${1:-}" = --test ]; then
  tests=${2:-$(cargo test --locked -p meh-app --target "$TARGET" --no-run 2>&1 | tee /dev/stderr | sed -n 's/.*Executable.*(\(.*\))$/\1/p')}
  [ -f "$tests" ] || fail "couldn't build the tests"
  [ -d "$SYSTEM32" ] || fail "to run them, give $tests to scripts/windows.sh --test in WSL"
  folder=$(local_app_data)/meh-tests
  mkdir -p "$folder"
  trap 'rm -rf "$folder"' EXIT
  cp "$tests" "$folder/tests.exe"
  loader=$(find "${tests%%/build/*}/build" -path '*/x64/WebView2Loader.dll' 2> /dev/null | head -n 1)
  cp "${loader:-$(dirname "$tests")/WebView2Loader.dll}" "$folder/"
  for test in native::hidden windows_clipboard; do
    (cd "$folder" && ./tests.exe --ignored --nocapture "$test")
  done
  exit
fi

run=yes
profile=debug
while [ $# -gt 0 ]; do
  case "$1" in
    --only-build) run='' ;;
    --release) profile=release ;;
    *) fail "don't know $1" ;;
  esac
  shift
done

rustup target list --installed | grep -qx "$TARGET" || fail "Rust can't build for Windows yet. Run: mise install"
command -v x86_64-w64-mingw32-gcc > /dev/null || fail "this needs a C compiler for Windows. Run: mise setup"
command -v clang > /dev/null || fail "this needs Clang to link for Windows. Run: mise setup"
[ "$(checksum "$(shaders_source)")" = "$(cat "$SHADERS/source.sha256")" ] ||
  fail "GPUI's shaders have changed. In WSL, run: scripts/windows.sh --shaders"

cargo build --locked -p meh-app --target "$TARGET" --profile "$([ "$profile" = release ] && echo release || echo dev)"

target=$(cargo metadata --format-version 1 --locked --no-deps | sed 's/.*"target_directory":"\([^"]*\)".*/\1/')
built="$target/$TARGET/$profile"
mkdir -p "$target/windows"
if [ "$profile" = release ]; then
  scripts/symbols.sh "$built/meh-app.exe" "$target/windows/meh-app.exe"
else
  cp "$built/meh-app.exe" "$target/windows/"
fi
cp "$(find "$built/build" -path '*/x64/WebView2Loader.dll' | head -n 1)" "$target/windows/"
rm -rf "$target/windows/speech"
scripts/speech.sh "$TARGET" "$target/windows/speech"
echo "built $target/windows/meh-app.exe"
[ -n "$run" ] || exit 0

[ -d "$SYSTEM32" ] || fail "to run it, copy that folder to a Windows PC"
folder=$(local_app_data)/meh-dev
mkdir -p "$folder"
cp "$target/windows/WebView2Loader.dll" "$folder/" 2> /dev/null || true
tries=0
until cp "$target/windows/meh-app.exe" "$folder/" 2> /dev/null; do
  tries=$((tries + 1))
  [ "$tries" -lt 20 ] || fail "couldn't replace meh-app.exe in $folder. Quit meh on Windows, also from the tray, then run this again"
  sleep 0.5
done
rm -rf "$folder/speech"
cp -r "$target/windows/speech" "$folder/"
if [ "$profile" = debug ]; then
  node scripts/traces.mjs --receive
  if [ -s target/traces-to ]; then
    MEH_TRACES_TO=$(cat target/traces-to)
    export MEH_TRACES_TO
  fi
fi
export WSLENV="MEH_TRACES_TO:MEHD:MEH_APP_HOME/p:MEH_HOME:RUST_LOG:RUST_BACKTRACE:${WSLENV:-}"
cd "$folder"
exec ./meh-app.exe
