#!/bin/sh

set -eu

version=0.17.1
builder=0.25.0
wheels=https://files.pythonhosted.org/packages
case "$(uname -s)-$(uname -m)" in
  Linux-x86_64)
    wheel=59/e3/2a34676370a11c36b7cd04ffb2439c1089c0530cf4b01408c77cf7f8d9c3/ziglang-$version-py3-none-manylinux_2_12_x86_64.manylinux2010_x86_64.musllinux_1_1_x86_64.whl
    sum=ea6cc5d87b033cf0aedfbc8f9549a908cae6c50ac31f1698188fa48a74524b54
    ;;
  Linux-aarch64)
    wheel=91/72/bb7c4f098ba3e535fa2ebefd9f26327ba63fb0672562959255cb5dd37aff/ziglang-$version-py3-none-manylinux_2_17_aarch64.manylinux2014_aarch64.musllinux_1_1_aarch64.whl
    sum=b7c5f02fccd40f89b999ee16a1f5ddced56e6182370f8affe494bcf8a28cf07e
    ;;
  Darwin-x86_64)
    wheel=17/f6/f4dfc8cf0e510980fda251a8edf99823b9446f5d7a2a6a24801e55e09c28/ziglang-$version-py3-none-macosx_13_0_x86_64.whl
    sum=4e0b4b9c02b8d0d220e9948010f860b62ff11d96abb39762eca5fa2ef3f7bc97
    ;;
  Darwin-arm64)
    wheel=ea/e1/4a9a97324fcf2d292c14a2e0121ea0df86c01d0c307ea24fa35aebaccd15/ziglang-$version-py3-none-macosx_13_0_arm64.whl
    sum=09953b6af7f64168b915180a42774f520f92d86ef6331b28e33915c7e1f0bb23
    ;;
  *) echo "there's no Zig here for $(uname -sm)" >&2; exit 1 ;;
esac
kept=${XDG_CACHE_HOME:-$HOME/.cache}/meh-dev
folder=$kept/zig-$version
zig=$folder/ziglang/zig

is_here() {
  [ -x "$zig" ] && [ "$(cargo-zigbuild --version 2> /dev/null)" = "cargo-zigbuild $builder" ]
}

case "${1:-}" in
  --install)
    if [ ! -x "$zig" ]; then
      mkdir -p "$kept"
      work=$(mktemp -d "$kept/new.XXXXXX")
      trap 'rm -rf "$work"' EXIT
      trap 'exit 1' INT TERM
      curl -fL --proto '=https' -o "$work/zig.zip" "$wheels/$wheel"
      [ "$(openssl dgst -sha256 -r "$work/zig.zip" | cut -d ' ' -f 1)" = "$sum" ] || { echo "Zig isn't the one that was expected" >&2; exit 1; }
      unzip -q "$work/zig.zip" -d "$work/zig"
      chmod 755 "$work/zig/ziglang/zig"
      rm -rf "$folder"
      mv "$work/zig" "$folder"
    fi
    is_here || cargo install --locked "cargo-zigbuild@$builder"
    ;;
  '')
    is_here || exit 1
    echo "$zig"
    ;;
  *) echo "don't know $1. There's --install" >&2; exit 1 ;;
esac
