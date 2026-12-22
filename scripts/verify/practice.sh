#!/bin/sh

set -eu
cd "$(dirname "$0")/../.."

fail() { echo "$*" >&2; exit 1; }
is_mac() { [ "$(uname -s)" = Darwin ]; }

kept=${XDG_CACHE_HOME:-$HOME/.cache}/meh-dev/practice
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
trap 'exit 1' HUP INT TERM
mkdir -p "$kept/scripts"
for key in key spare; do
  [ -f "$kept/$key.pem" ] || (umask 077 && openssl ecparam -name prime256v1 -genkey -noout -out "$kept/$key.pem")
done
MEH_BUILT_FOR=production MEH_COMMIT=$(git rev-parse HEAD)
MEH_RELEASE_KEYS="$(scripts/release.sh --public "$kept/key.pem") $(scripts/release.sh --public "$kept/spare.pem")"
MEH_SENTRY_DSN=none MEH_GITHUB_APP=none MEH_SENTRY_APP=none
export MEH_BUILT_FOR MEH_COMMIT MEH_RELEASE_KEYS MEH_SENTRY_DSN MEH_GITHUB_APP MEH_SENTRY_APP
echo "$MEH_RELEASE_KEYS" > "$kept/keys"
if is_mac; then
  [ "$(uname -m)" = arm64 ] || fail "this needs a Mac with Apple silicon"
  . scripts/mac-identity.sh
  mac_identity_load "$work"
  scripts/mac-check.sh
else
  git clone --quiet "file://$PWD" "$work/meh"
fi
cp scripts/release.sh scripts/set.sh scripts/install.sh scripts/notice.txt "$kept/scripts/"
for version in ${*:-0.0.8 0.0.9}; do
  MEH_VERSION=$version MEH_BUILD=${version##*.}
  export MEH_VERSION MEH_BUILD
  made=$work/$version
  if is_mac; then built=darwin-arm64; else built=linux-x64; fi
  scripts/mehd.sh --release "$made" "$built"
  for other in linux-x64 linux-arm64 darwin-x64 darwin-arm64; do
    [ "$other" = "$built" ] || cp "$made/mehd-$built" "$made/mehd-$other"
  done
  if is_mac; then
    scripts/package.sh "$made/mehd-$built" "$made"
  else
    scripts/in-ubuntu.sh 22.04 "$work/meh" "$made" scripts/package.sh /out/mehd-linux-x64 /out
    scripts/in-ubuntu.sh 24.04 "$work/meh" "$made" scripts/package.sh --windows /out/mehd-linux-x64 /out
  fi
  printf '[workspace.package]\nversion = "%s"\n' "$version" > "$kept/Cargo.toml"
  mkdir -p "$work/signed"
  sh "$kept/scripts/release.sh" "$kept/key.pem" "$work/signed" "$made"/mehd-* "$made"/meh-*
  mkdir -p "$kept/releases/$version"
  mv "$work/signed/$version"/* "$work/signed/install" "$work/signed/notice" "$kept/releases/$version/"
  sleep 1
done
echo "$kept/releases has them"
