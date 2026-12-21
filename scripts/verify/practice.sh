#!/bin/sh

set -eu
cd "$(dirname "$0")/../.."

kept=${XDG_CACHE_HOME:-$HOME/.cache}/meh-dev/practice
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
trap 'exit 1' HUP INT TERM
mkdir -p "$kept/scripts"
for key in key spare; do
  [ -f "$kept/$key.pem" ] || (umask 077 && openssl ecparam -name prime256v1 -genkey -noout -out "$kept/$key.pem")
done
unset MEH_DEV_BUILD
MEH_RELEASE_KEYS="$(scripts/release.sh --public "$kept/key.pem") $(scripts/release.sh --public "$kept/spare.pem")"
MEH_SENTRY_DSN=none MEH_GITHUB_APP=none MEH_SENTRY_APP=none
export MEH_RELEASE_KEYS MEH_SENTRY_DSN MEH_GITHUB_APP MEH_SENTRY_APP
echo "$MEH_RELEASE_KEYS" > "$kept/keys"
git clone --quiet "file://$PWD" "$work/meh"
cp scripts/release.sh scripts/install.sh scripts/notice.txt "$kept/scripts/"
for version in ${*:-0.0.8 0.0.9}; do
  MEH_VERSION=$version
  export MEH_VERSION
  made=$work/$version
  scripts/mehd.sh --release "$made" linux-x64
  for other in linux-arm64 darwin-x64 darwin-arm64; do cp "$made/mehd-linux-x64" "$made/mehd-$other"; done
  scripts/in-ubuntu.sh 22.04 "$work/meh" "$made" scripts/package.sh /out/mehd-linux-x64 /out
  printf '[workspace.package]\nversion = "%s"\n' "$version" > "$kept/Cargo.toml"
  mkdir -p "$work/signed"
  sh "$kept/scripts/release.sh" "$kept/key.pem" "$work/signed" "$made"/mehd-* "$made"/meh-*
  mkdir -p "$kept/releases/$version"
  mv "$work/signed/$version"/* "$work/signed/install" "$work/signed/notice" "$kept/releases/$version/"
  sleep 1
done
echo "$kept/releases has them"
