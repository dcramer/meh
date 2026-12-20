#!/bin/sh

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
from=$(cd "$(dirname "$mehd")" && pwd)
[ -f "$mehd" ] || fail "there's no $mehd"
case "$name" in
  mehd-linux-x64) triple=x86_64-unknown-linux-gnu ;;
  mehd-linux-arm64) triple=aarch64-unknown-linux-gnu ;;
  mehd-darwin-x64) triple=x86_64-apple-darwin ;;
  mehd-darwin-arm64) triple=aarch64-apple-darwin ;;
  *) fail "$name isn't a name mehd has in a release" ;;
esac
all='mehd-linux-x64 mehd-linux-arm64 mehd-darwin-x64 mehd-darwin-arm64'
for one in $all; do
  [ -f "$from/$one" ] || fail "the app has to carry every mehd, and there's no $from/$one"
done
chip=${name##*-}
version=${MEH_VERSION:-$(scripts/version.sh)}
export MEH_VERSION="$version"
numbers=${version%%-*}
case "$version" in *-dev.*) build=${version#*-dev.} build=${build%%+*} ;; *) build=0 ;; esac
if [ "$name" = mehd-darwin-x64 ] && ! arch -x86_64 /usr/bin/true 2> /dev/null; then
  echo "can't try $name here, because this Mac has no Rosetta"
else
  said=$("$mehd" --version) || fail "$mehd doesn't run"
  [ "${said##* }" = "$version" ] || fail "$mehd says it's $said, but this is $version"
fi
carry() {
  for one in $all; do
    [ "$one" = "${2:-}" ] || install -m 755 "$from/$one" "$1/"
  done
}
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
  cp "$target/windows/WebView2Loader.dll" "$work/"
  cp -r "$target/windows/speech" "$work/"
  carry "$work"
  makensis -V2 -DVERSION="$version" -DNUMBERS="$numbers.$build" -DFROM="$work" -DTO="$to/meh-windows-x64.exe" crates/meh-app/windows/setup.nsi
  echo "made $to/meh-windows-x64.exe"
  exit
fi

cargo build --locked --release -p meh-app --target "$triple"
app="$work/meh-app"
scripts/symbols.sh "$target/$triple/release/meh-app" "$app"
scripts/speech.sh "$triple" "$work/speech"

case "$name" in
  mehd-linux-*)
    mkdir "$work/meh"
    install -m 755 "$app" "$work/meh/"
    mv "$work/speech" "$work/meh/"
    carry "$work/meh"
    install -m 644 "$icons/512.png" "$work/meh/meh.png"
    tar -czf "$to/meh-linux-$chip.tar.gz" --owner=0 --group=0 -C "$work" meh
    echo "made $to/meh-linux-$chip.tar.gz"
    ;;
  mehd-darwin-*)
    bundle="$work/disk/meh.app/Contents"
    mkdir -p "$bundle/MacOS" "$bundle/Resources"
    cp "$app" "$mehd" "$bundle/MacOS/"
    chmod 755 "$bundle/MacOS/"*
    mv "$work/speech" "$bundle/MacOS/"
    carry "$bundle/Resources" "$name"
    cp "$icons/meh.icns" "$bundle/Resources/"
    sed "s/@VERSION@/$version/; s/@NUMBERS@/$numbers/" crates/meh-app/macos/Info.plist > "$bundle/Info.plist"
    codesign --verify --strict "$bundle/MacOS/$name"
    microphone=crates/meh-app/macos/microphone.plist
    scripts/mac-sign.sh tools.meh.speech --entitlements "$microphone" "$bundle/MacOS/speech/meh-speech"
    scripts/mac-sign.sh tools.meh.app --entitlements "$microphone" "$work/disk/meh.app"
    ln -s /Applications "$work/disk/Applications"
    disk="$to/meh-mac-$chip.dmg"
    hdiutil create -quiet -ov -volname meh -srcfolder "$work/disk" -format UDZO "$disk"
    if [ -n "${MAC_IDENTITY:-}" ]; then
      codesign --timestamp --sign "$MAC_IDENTITY" "$disk"
      # shellcheck disable=SC2086
      xcrun notarytool submit "$disk" --wait ${MAC_NOTARY:?says how to sign in to Apple}
      xcrun stapler staple "$disk"
    fi
    echo "made $disk"
    ;;
esac
