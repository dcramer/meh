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
runs() {
  if [ "$name" = mehd-darwin-x64 ] && ! arch -x86_64 /usr/bin/true 2> /dev/null; then
    echo "can't try $1 here, because this Mac has no Rosetta"
    return
  fi
  said=$("$1" --version) || fail "$1 doesn't run"
  [ "${said##* }" = "$version" ] || fail "$1 says it's $said, but this is $version"
}
runs "$mehd"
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

seconds_to_send=900
minutes_to_decide=30
notary() {
  seconds=$1 does=$2 what=$3
  shift 3
  perl -e 'alarm shift; exec @ARGV or die "no $ARGV[0]: $!\n"' "$seconds" xcrun notarytool "$does" "$what" "$@" \
    --key "$apple_key_path" --key-id "$apple_key_id" --issuer "$apple_issuer"
}
its() { printf '%s' "$2" | sed -n 's/.*"'"$1"'"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p'; }
kb_to_spare=204800
pack_disk() {
  bytes=$(find "$1" -type f -exec cat {} + | wc -c)
  hdiutil create -ov -volname meh -srcfolder "$1" -size "$((bytes / 1024 + kb_to_spare))k" -format UDZO "$2" > "$work/said" 2>&1 ||
    fail "macOS can't make $2: $(cat "$work/said")
Its files have $((bytes / 1024)) KB, and take $(du -sk "$1" | cut -f 1) KB on this disk:
$(df -k "$work")"
}
notarize() {
  submission=''
  for try in first second; do
    echo "sending $1 to Apple, for the $try time"
    result=$(notary "$seconds_to_send" submit "$1" --output-format json) || echo "that ended with $?" >&2
    submission=$(its id "$result")
    [ -z "$submission" ] || break
    printf '%s\n' "$result" >&2
  done
  [ -n "$submission" ] || fail "couldn't send $1 to Apple"
  echo "Apple has it, as $submission"
  result=$(notary $((minutes_to_decide * 60 + 60)) wait "$submission" --timeout "${minutes_to_decide}m" --output-format json) || true
  status=$(its status "$result")
  case "$status" in
    Accepted) ;;
    Invalid | Rejected)
      notary 60 log "$submission" >&2 || true
      fail "Apple didn't accept $1 ($status)"
      ;;
    *) fail "Apple hasn't decided about $1 yet. Ask again with: xcrun notarytool info $submission" ;;
  esac
}

case "$name" in
  mehd-darwin-*)
    if [ -n "${MAC_IDENTITY:-}" ] || [ -n "${MAC_SIGN:-}" ]; then
      [ -n "${MAC_IDENTITY:-}" ] || fail "MAC_SIGN is set, but MAC_IDENTITY isn't"
      . scripts/apple-key.sh
      apple_key_load "$work" || fail "notarizing requires an App Store Connect .p8 key. docs/releasing.md says how to set it up"
    fi
    ;;
esac

if [ -n "$windows" ]; then
  [ "$name" = mehd-linux-x64 ] || fail "the Windows app needs mehd-linux-x64"
  command -v makensis > /dev/null || fail "this needs makensis. Run: mise setup"
  scripts/windows.sh --only-build --release
  cp "$target/windows/meh-app.exe" "$work/meh.exe"
  cp "$target/windows/WebView2Loader.dll" "$work/"
  cp -r "$target/windows/speech" "$work/"
  carry "$work"
  makensis -V2 -DVERSION="$version" -DNUMBERS="$numbers.$build" -DFROM="$work" -DTO="$to/meh-windows-x64.exe" crates/meh-app/windows/setup.nsi
  echo "made $to/meh-windows-x64.exe"
  exit
fi

case "$name" in mehd-darwin-*) . scripts/oldest-macos.sh ;; esac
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
    for one in $all; do
      case "$one" in
        "$name") ;;
        mehd-darwin-*) install -m 755 "$from/$one" "$bundle/MacOS/" ;;
        *) install -m 755 "$from/$one" "$bundle/Resources/" ;;
      esac
    done
    cp "$icons/meh.icns" "$bundle/Resources/"
    sed "s/@VERSION@/$version/; s/@NUMBERS@/$numbers/" crates/meh-app/macos/Info.plist > "$bundle/Info.plist"
    codesign --verify --strict "$bundle/MacOS/$name"
    microphone=crates/meh-app/macos/microphone.plist
    scripts/mac-sign.sh tools.meh.speech --entitlements "$microphone" "$bundle/MacOS/speech/meh-speech"
    scripts/mac-sign.sh tools.meh.app --entitlements "$microphone" "$work/disk/meh.app"
    if [ -n "${MAC_IDENTITY:-}" ]; then
      scripts/mac-verify.sh --app "$work/disk/meh.app" "$mehd"
    else
      scripts/mac-verify.sh --ad-hoc --app "$work/disk/meh.app" "$mehd"
    fi
    runs "$bundle/MacOS/meh-app"
    ln -s /Applications "$work/disk/Applications"
    disk="$to/meh-mac-$chip.dmg"
    pack_disk "$work/disk" "$disk"
    if [ -n "${MAC_IDENTITY:-}" ]; then
      if [ -n "${MAC_KEYCHAIN:-}" ]; then
        codesign --force --timestamp --keychain "$MAC_KEYCHAIN" --sign "$MAC_IDENTITY" "$disk"
      else
        codesign --force --timestamp --sign "$MAC_IDENTITY" "$disk"
      fi
      notarize "$disk"
      xcrun stapler staple "$disk"
      scripts/mac-verify.sh --dmg "$disk"
    fi
    echo "made $disk"
    ;;
esac
