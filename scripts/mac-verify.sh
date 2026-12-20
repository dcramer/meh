#!/bin/sh

set -eu

fail() { echo "$*" >&2; exit 1; }

ad_hoc=''
if [ "${1:-}" = --ad-hoc ]; then
  ad_hoc=yes
  shift
fi

expected_team=''

check_developer_id() {
  info=$1
  subject=$2
  printf '%s\n' "$info" | grep -q '^Authority=Developer ID Application: ' ||
    fail "$subject isn't signed with a Developer ID Application certificate"
  team=$(printf '%s\n' "$info" | sed -n 's/^TeamIdentifier=//p' | head -n 1)
  [ -n "$team" ] && [ "$team" != 'not set' ] || fail "$subject has no Apple team identifier"
  if [ -z "$expected_team" ]; then
    expected_team=$team
  elif [ "$team" != "$expected_team" ]; then
    fail "$subject is signed by team $team, not $expected_team"
  fi
  printf '%s\n' "$info" | grep -q '^Timestamp=' || fail "$subject has no secure timestamp"
}

check_libraries() {
  target=$1
  bad=$(otool -L "$target" | awk 'NR > 1 { print $1 }' |
    grep -vE '^(/System/Library/|/usr/lib/|@rpath/|@executable_path/|@loader_path/)' || true)
  [ -z "$bad" ] || fail "$target links non-system libraries: $bad"
}

check_binary() {
  want=$1
  target=$2
  codesign --verify --strict "$target" 2> /dev/null || fail "$target failed codesign verification"
  info=$(codesign --display --verbose=4 "$target" 2>&1)
  got=$(printf '%s\n' "$info" | sed -n 's/^Identifier=//p' | head -n 1)
  [ "$got" = "$want" ] || fail "$target has identifier ${got:-none}, not $want"
  if [ -z "$ad_hoc" ]; then
    check_developer_id "$info" "$target"
    printf '%s\n' "$info" | grep -qE '^CodeDirectory .*[(,]runtime[,)]' || fail "$target doesn't have hardened runtime enabled"
  fi
  mach=$target
  if [ -d "$target" ]; then
    mach="$target/Contents/MacOS/meh-app"
  fi
  check_libraries "$mach"
}

check_entitlement() {
  target=$1
  key=$2
  ent=$(codesign --display --entitlements - --xml "$target" 2> /dev/null || true)
  printf '%s' "$ent" | tr -d '\n\r\t ' | grep -q "<key>$key</key><true/>" ||
    fail "$target is missing entitlement $key"
}

case "${1:-}" in
  --binary)
    [ $# = 3 ] || fail "usage: mac-verify.sh [--ad-hoc] --binary <identifier> <path>"
    check_binary "$2" "$3"
    ;;
  --app)
    [ $# -ge 2 ] && [ $# -le 3 ] || fail "usage: mac-verify.sh [--ad-hoc] --app <meh.app> [mehd]"
    app=$2
    original_mehd=${3:-}
    codesign --verify --deep --strict "$app" 2> /dev/null || fail "$app failed deep codesign verification"
    check_binary tools.meh.app "$app"
    check_entitlement "$app" com.apple.security.device.audio-input
    check_binary tools.meh.speech "$app/Contents/MacOS/speech/meh-speech"
    check_entitlement "$app/Contents/MacOS/speech/meh-speech" com.apple.security.device.audio-input
    found_mehd=''
    for bin in "$app/Contents/MacOS"/mehd-darwin-*; do
      [ -f "$bin" ] || continue
      found_mehd=yes
      check_binary tools.meh.mehd "$bin"
    done
    [ -n "$found_mehd" ] || fail "$app has no mehd-darwin-* in Contents/MacOS"
    for stray in "$app/Contents/Resources"/mehd-darwin-*; do
      [ ! -e "$stray" ] || fail "$(basename "$stray") belongs in Contents/MacOS, not Contents/Resources"
    done
    if [ -n "$original_mehd" ]; then
      bundled="$app/Contents/MacOS/$(basename "$original_mehd")"
      want_sum=$(shasum -a 256 "$original_mehd" | awk '{ print $1 }')
      got_sum=$(shasum -a 256 "$bundled" | awk '{ print $1 }')
      [ "$want_sum" = "$got_sum" ] || fail "$bundled changed when signing $app"
    fi
    if [ -z "$ad_hoc" ] && command -v syspolicy_check > /dev/null 2>&1; then
      syspolicy_check notary-submission "$app" > /dev/null || fail "$app failed syspolicy_check notary-submission"
    fi
    ;;
  --dmg)
    [ -z "$ad_hoc" ] || fail "--dmg requires a signed and notarized disk image"
    [ $# = 2 ] || fail "usage: mac-verify.sh --dmg <disk.dmg>"
    disk=$2
    codesign --verify --strict "$disk" 2> /dev/null || fail "$disk failed codesign verification"
    info=$(codesign --display --verbose=4 "$disk" 2>&1)
    check_developer_id "$info" "$disk"
    xcrun stapler validate "$disk" > /dev/null || fail "$disk has no valid notarization staple"
    mount=$(mktemp -d)
    trap 'hdiutil detach -quiet "$mount" 2> /dev/null || true; rmdir "$mount" 2> /dev/null || true' EXIT
    hdiutil attach -quiet -nobrowse -readonly -mountpoint "$mount" "$disk"
    codesign --verify --deep --strict "$mount/meh.app" 2> /dev/null || fail "meh.app in $disk failed deep codesign verification"
    if command -v syspolicy_check > /dev/null 2>&1; then
      syspolicy_check distribution "$mount/meh.app" > /dev/null || fail "meh.app in $disk failed syspolicy_check distribution"
    fi
    ;;
  *)
    fail "usage: mac-verify.sh [--ad-hoc] --binary <id> <path> | --app <meh.app> [mehd] | --dmg <disk.dmg>"
    ;;
esac
