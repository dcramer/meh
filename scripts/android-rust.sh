#!/bin/sh
set -eu
cd "$(dirname "$0")/.."

target=$1
case "$target" in
  x86_64-linux-android) abi=x86_64 ;;
  aarch64-linux-android) abi=arm64-v8a ;;
  *) echo "No Android build for $target" >&2; exit 1 ;;
esac

sdk=${ANDROID_HOME:-$HOME/Android/Sdk}
ndk=${ANDROID_NDK_HOME:-$sdk/ndk/29.0.14206865}
[ -d "$ndk" ] || { echo "this needs the Android SDK, with NDK 29.0.14206865 in $ndk" >&2; exit 1; }
rustup target add "$target"
host=$(uname -s | tr '[:upper:]' '[:lower:]')
bin=$ndk/toolchains/llvm/prebuilt/$host-x86_64/bin
export PATH="$sdk/cmake/3.31.6/bin:$bin:$PATH"
export TARGET_CC="$bin/${target}28-clang"
export TARGET_CXX="$bin/${target}28-clang++"
export TARGET_AR="$bin/llvm-ar"
export CMAKE_TOOLCHAIN_FILE="$ndk/build/cmake/android.toolchain.cmake"
export TRANSCRIBE_CMAKE_ARGS="-DANDROID_ABI=$abi -DANDROID_PLATFORM=android-28 -DGGML_NATIVE=OFF -DCMAKE_C_FLAGS= -DCMAKE_CXX_FLAGS= -DCMAKE_ASM_FLAGS="
cargo rustc --locked -p meh-phone --lib --crate-type staticlib --target "$target" --target-dir target/android-rust
