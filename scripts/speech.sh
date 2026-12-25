#!/bin/sh

set -eu
cd "$(dirname "$0")/.."

fail() { echo "$*" >&2; exit 1; }

[ $# = 2 ] || fail "say which target to build meh-speech for, and which folder to put it in"
triple=$1
mkdir -p "$2"
to=$(cd "$2" && pwd)
[ -z "$(ls -A "$to")" ] || fail "$to isn't empty"
case "$triple" in
  *-windows-gnu)
    command -v x86_64-w64-mingw32-g++ > /dev/null || fail "this needs a C++ compiler for Windows. Run: mise setup"
    runtime='-static-libgcc -static-libstdc++ -Wl,--exclude-libs,libgcc_eh.a:libgcc.a:libstdc++.a:libsupc++.a'
    export TRANSCRIBE_CMAKE_ARGS="-DCMAKE_SHARED_LINKER_FLAGS=\"$runtime\" -DCMAKE_MODULE_LINKER_FLAGS=\"$runtime\""
    export PATH="$PWD/scripts:$PATH"
    strip=x86_64-w64-mingw32-strip program=meh-speech.exe
    ;;
  aarch64-*-linux-gnu)
    export CC=clang CXX=clang++
    export TRANSCRIBE_CMAKE_ARGS='-DGGML_NATIVE=OFF -DGGML_CPU_ALL_VARIANTS=ON'
    strip=strip program=meh-speech
    ;;
  *-apple-darwin)
    . scripts/oldest-macos.sh
    strip=strip program=meh-speech
    ;;
  *) strip=strip program=meh-speech ;;
esac

said=$(cargo build --locked --release -p meh-speech --target "$triple" --message-format=json-render-diagnostics)
engine=$(echo "$said" | sed -n '/"build-script-executed".*transcribe-cpp-sys/s/.*"out_dir":"\([^"]*\)".*/\1/p')
[ -d "$engine" ] || fail "can't find what transcribe-cpp-sys built"
target=$(cargo metadata --format-version 1 --locked --no-deps | sed 's/.*"target_directory":"\([^"]*\)".*/\1/')

scripts/symbols.sh "$target/$triple/release/$program" "$to/$program"
chmod 755 "$to/$program"
case "$triple" in
  *-windows-gnu)
    cp "$engine"/bin/*.dll "$to/"
    "$strip" "$to"/*.dll
    ;;
  *-linux-gnu)
    cp "$engine"/lib/libggml-cpu*.so "$to/"
    for library in "$engine"/lib/*.so.*.*.*; do
      cp "$library" "$to/$(objdump -p "$library" | sed -n 's/^ *SONAME *//p')"
    done
    "$strip" --strip-unneeded "$to"/*.so*
    ;;
esac
echo "built $to/$program"
