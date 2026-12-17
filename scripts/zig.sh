#!/bin/sh

set -eu

version=0.17.1
builder=0.25.0
wheels=https://files.pythonhosted.org/packages
case "$(uname -m)" in
  x86_64)
    wheel=59/e3/2a34676370a11c36b7cd04ffb2439c1089c0530cf4b01408c77cf7f8d9c3/ziglang-$version-py3-none-manylinux_2_12_x86_64.manylinux2010_x86_64.musllinux_1_1_x86_64.whl
    sum=ea6cc5d87b033cf0aedfbc8f9549a908cae6c50ac31f1698188fa48a74524b54
    ;;
  aarch64)
    wheel=91/72/bb7c4f098ba3e535fa2ebefd9f26327ba63fb0672562959255cb5dd37aff/ziglang-$version-py3-none-manylinux_2_17_aarch64.manylinux2014_aarch64.musllinux_1_1_aarch64.whl
    sum=b7c5f02fccd40f89b999ee16a1f5ddced56e6182370f8affe494bcf8a28cf07e
    ;;
  *) echo "there's no Zig here for $(uname -m)" >&2; exit 1 ;;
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
      echo "$sum  $work/zig.zip" | sha256sum -c --quiet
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
