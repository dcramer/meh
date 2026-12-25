#!/bin/sh

set -eu
beside_rustc=$(dirname "$(command -v rust-lld)")
exec clang --target=x86_64-w64-mingw32 --ld-path="$beside_rustc/gcc-ld/ld.lld" "$@"
