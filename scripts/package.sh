#!/bin/sh
# Builds the desktop app and packs it with the mehd it installs:
#
#   scripts/package.sh <mehd-system-chip> <folder>
#   scripts/package.sh --windows <mehd-linux-x64> <folder>
#
# The first packs for the system that mehd is for, and has to run there: a .deb and a
# .tar.gz on Linux, a .dmg on macOS. The second makes the Windows installer, on Linux, and
# needs makensis. Its mehd is for WSL.
#
# ./dev package builds the mehd too, and calls this.
#
# Without a certificate, macOS and Windows warn people about the app. For macOS, name one in
# MAC_IDENTITY, and in MAC_NOTARY what notarytool should use: --keychain-profile <name>.

set -eu
cd "$(dirname "$0")/.."

fail() { echo "$*" >&2; exit 1; }

windows=''
if [ "${1:-}" = --windows ]; then windows=yes; shift; fi
[ $# = 2 ] || fail "say which mehd to pack, and where to put the result"
mehd=$1
mkdir -p "$2"
to=$(cd "$2" && pwd)
name=$(basename "$mehd")
[ -f "$mehd" ] || fail "there's no $mehd"
case "$name" in
  mehd-linux-x64) triple=x86_64-unknown-linux-gnu debian=amd64 ;;
  mehd-linux-arm64) triple=aarch64-unknown-linux-gnu debian=arm64 ;;
  mehd-darwin-x64) triple=x86_64-apple-darwin ;;
  mehd-darwin-arm64) triple=aarch64-apple-darwin ;;
  *) fail "$name isn't a name mehd has in a release" ;;
esac
chip=${name##*-}
version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' Cargo.toml)
# One that was linked wrong crashes when it starts, and nothing else would notice.
if [ "$name" = mehd-darwin-x64 ] && ! arch -x86_64 /usr/bin/true 2> /dev/null; then
  echo "can't try $name here, because this Mac has no Rosetta"
else
  said=$("$mehd" --version) || fail "$mehd doesn't run"
  [ "$said" = "meh $version" ] || fail "$mehd says it's $said, but this is $version"
fi
target=$(cargo metadata --format-version 1 --locked --no-deps | sed 's/.*"target_directory":"\([^"]*\)".*/\1/')
icons=crates/meh-app/icons
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
trap 'exit 1' INT TERM

if [ -n "$windows" ]; then
  [ "$name" = mehd-linux-x64 ] || fail "the Windows app needs mehd-linux-x64"
  command -v makensis > /dev/null || fail "this needs makensis. Run: ./dev setup"
  scripts/windows.sh --only-build --release
  cp "$target/windows/meh-app.exe" "$work/meh.exe"
  cp "$target/windows/WebView2Loader.dll" "$mehd" "$work/"
  makensis -V2 -DVERSION="$version" -DFROM="$work" -DTO="$to/meh-windows-x64.exe" crates/meh-app/windows/setup.nsi
  echo "made $to/meh-windows-x64.exe"
  exit
fi

cargo build --locked --release -p meh-app --target "$triple"
app="$target/$triple/release/meh-app"

case "$name" in
  mehd-linux-*)
    root="$work/deb"
    install -D -m 755 "$app" "$root/usr/lib/meh/meh-app"
    install -m 755 "$mehd" "$root/usr/lib/meh/$name"
    install -D -m 644 crates/meh-app/linux/meh.desktop "$root/usr/share/applications/meh.desktop"
    for size in 48 128 256 512; do
      install -D -m 644 "$icons/$size.png" "$root/usr/share/icons/hicolor/${size}x$size/apps/meh.png"
    done
    # Vulkan is looked for when it starts, so nothing else would say it's needed.
    glibc=$(objdump -T "$app" | grep -o 'GLIBC_[0-9.]*' | sort -Vu | tail -n 1 | cut -d _ -f 2)
    mkdir "$root/DEBIAN"
    cat > "$root/DEBIAN/control" << CONTROL
Package: meh
Version: $version
Architecture: $debian
Maintainer: meh <https://meh.tools>
Installed-Size: $(du -sk "$root/usr" | cut -f 1)
Depends: git, libc6 (>= $glibc), libgcc-s1, libgtk-3-0, libsoup-3.0-0, libvulkan1, libwebkit2gtk-4.1-0, libxcb1, libxkbcommon0, libxkbcommon-x11-0
Recommends: mesa-vulkan-drivers
Section: devel
Priority: optional
Homepage: https://meh.tools
Description: Run coding agents on your computers
CONTROL
    dpkg-deb --root-owner-group -Zxz --build "$root" "$to/meh-linux-$chip.deb" > /dev/null
    # For everything else: the same two programs, to put where you like.
    mkdir "$work/meh"
    cp "$root/usr/lib/meh/"* "$icons/512.png" "$work/meh/"
    mv "$work/meh/512.png" "$work/meh/meh.png"
    tar -czf "$to/meh-linux-$chip.tar.gz" --owner=0 --group=0 -C "$work" meh
    echo "made $to/meh-linux-$chip.deb and .tar.gz"
    ;;
  mehd-darwin-*)
    bundle="$work/disk/meh.app/Contents"
    mkdir -p "$bundle/MacOS" "$bundle/Resources"
    cp "$app" "$mehd" "$bundle/MacOS/"
    chmod 755 "$bundle/MacOS/"*
    cp "$icons/meh.icns" "$bundle/Resources/"
    sed "s/@VERSION@/$version/" crates/meh-app/macos/Info.plist > "$bundle/Info.plist"
    # Inside first: the app's signature covers what's in it. A dash signs it as nobody's.
    for part in "$bundle/MacOS/$name" "$work/disk/meh.app"; do
      if [ -n "${MAC_IDENTITY:-}" ]; then
        codesign --force --options runtime --timestamp --sign "$MAC_IDENTITY" "$part"
      else
        codesign --force --sign - "$part"
      fi
    done
    ln -s /Applications "$work/disk/Applications"
    disk="$to/meh-mac-$chip.dmg"
    hdiutil create -quiet -ov -volname meh -srcfolder "$work/disk" -format UDZO "$disk"
    if [ -n "${MAC_IDENTITY:-}" ]; then
      codesign --timestamp --sign "$MAC_IDENTITY" "$disk"
      # shellcheck disable=SC2086 # More than one argument.
      xcrun notarytool submit "$disk" --wait ${MAC_NOTARY:?says how to sign in to Apple}
      xcrun stapler staple "$disk"
    fi
    echo "made $disk"
    ;;
esac
