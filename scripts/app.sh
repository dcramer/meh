#!/bin/sh

set -eu
cd "$(dirname "$0")/.."

fail() { echo "$*" >&2; exit 1; }

command=$1
[ $# = 1 ] || exec mise run "$MISE_TASK_NAME" --help
app=${usage_app:-}
release=${usage_release:+--release}
with_mehd=${usage_mehd:-}
sign=${usage_sign:-}
only_mehd=''
[ "$app" != mehd ] || { only_mehd=yes app=''; }

case "$(uname -s)" in
  Darwin) system=mac ;;
  Linux) system=linux ;;
  *) fail 'meh is built on Linux or macOS. On Windows, run this in WSL' ;;
esac
if [ -z "$app" ]; then
  app=$system
  if [ -z "$only_mehd" ] && command -v wslpath > /dev/null; then app=windows; fi
fi

case "$app-$system" in
  windows-linux | linux-linux | mac-mac) ;;
  mac-*) fail "the Mac app can only be built on a Mac, or by the release workflow on GitHub" ;;
  windows-*) fail 'the Windows app is built on Linux' ;;
  linux-*) fail 'the Linux app is built on Linux' ;;
esac
if [ "$command-$app" = install-windows ] && ! command -v wslpath > /dev/null; then
  fail 'the Windows app is installed from WSL. For a PC elsewhere, run: mise package windows'
fi
[ "$app" != linux ] || [ -n "$only_mehd" ] || pkg-config --exists webkit2gtk-4.1 || fail 'run this first: mise setup'

. scripts/built-in.sh

if [ -n "$sign" ]; then
  [ "$system" = mac ] && [ "$app" = mac ] || fail "--sign is for macOS builds on a Mac"
fi

newer=''
[ "$command" != run ] || [ -n "$with_mehd" ] || newer=$(scripts/follow.sh)

if [ "$command" = install ] || [ "$command" = package ] || [ -n "$with_mehd$newer" ]; then
  MEH_VERSION=${MEH_VERSION:-$(scripts/version.sh)}
  MEH_BUILD=${MEH_BUILD:-$(scripts/version.sh --build)}
  export MEH_VERSION MEH_BUILD
  here=$(scripts/kind.sh)
  mkdir -p target/packages
  made=$(mktemp -d "$(cd target/packages && pwd -P)/.made-XXXXXX")
  sign_dir=''
  trap 'rm -rf "$sign_dir" "$made"' EXIT
  trap 'exit 1' INT TERM HUP
fi

if [ "$command" = install ] || [ "$command" = package ]; then
  if [ "$system" = mac ] && { [ -n "$sign" ] || [ -n "${MAC_SIGN:-}" ]; }; then
    sign_dir=$(mktemp -d)
    . scripts/mac-identity.sh
    mac_identity_load "$sign_dir"
    if [ -z "$only_mehd" ]; then
      . scripts/apple-key.sh
      apple_key_load "$sign_dir" || fail "notarizing requires an App Store Connect .p8 key. docs/releasing.md says how to set it up"
    fi
  fi
  scripts/mehd.sh --release "$made"
  if [ "$command" = install ]; then
    "$made/mehd-$here" steps | scripts/steps.sh
    scripts/set.sh "$made" "$made"/mehd-*
  fi
  if [ -z "$only_mehd" ]; then
    chip=${here##*-} windows=''
    case "$app" in
      windows) package=meh-windows-$chip.exe windows=--windows ;;
      linux) package=meh-linux-$chip.tar.gz ;;
      mac) package=meh-mac-$chip.dmg ;;
    esac
    packages=$made
    [ "$command" = install ] || packages=target/packages
    scripts/package.sh $windows "$made/mehd-$here" "$packages"
    [ "$command" = package ] || scripts/install-built.sh "$packages/$package"
  fi
  [ "$command" = install ] || exit 0
  scripts/install-built.sh "$made"
  exit
fi

if [ -n "$with_mehd$newer" ]; then
  if [ -n "$newer" ]; then
    echo "your devices get build $newer of mehd too"
    scripts/mehd.sh $release "$made"
    "$made/mehd-$here" steps | scripts/steps.sh
    scripts/set.sh "$made" "$made"/mehd-*
    scripts/give.sh "$made" || echo "so not every device has the new mehd" >&2
  else
    scripts/mehd.sh $release "$made" "$here"
    "$made/mehd-$here" steps | scripts/steps.sh
    runs=$(scripts/give.sh --runs "$made")
    kind=${runs%% *}
    [ "$kind" = "$here" ] || scripts/mehd.sh $release "$made" "$kind"
    scripts/set.sh "$made" "$made/mehd-$kind"
    scripts/give.sh "$made"
  fi
  rm -rf "$made"
  trap - EXIT INT TERM HUP
  unset MEH_VERSION MEH_BUILD
fi

[ "$command" != run ] || [ -n "$release" ] || node scripts/traces.mjs --receive

if [ "$app" = windows ]; then
  only=''
  [ "$command" = run ] || only=--only-build
  exec scripts/windows.sh $only $release
fi

built=${CARGO_TARGET_DIR:-target}/$([ -n "$release" ] && echo release || echo debug)
program=$built/meh-app
mehd_too=''
[ "$command" = run ] || mehd_too='-p mehd'
# shellcheck disable=SC2086
cargo build --locked $release -p meh-app $mehd_too
if [ -n "$release" ]; then
  rm -rf "$built/speech"
  scripts/speech.sh "$(rustc -vV | sed -n 's/^host: //p')" "$built/speech"
else
  cargo build --locked -p meh-speech
  scripts/speech-beside.sh "$built"
fi
if [ "$command" = build ]; then
  echo "built $program"
  exit
fi
exec scripts/as-your-shell.sh "$program"
