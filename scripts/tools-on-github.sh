#!/bin/sh

set -eu
cd "$(dirname "$0")/.."

[ $# != 0 ] || { echo 'say which tools from mise.toml' >&2; exit 1; }
version=$(sed -n 's/^min_version = "\(.*\)"$/\1/p' mise.toml)
case "$(uname -s)-$(uname -m)" in
  Linux-x86_64) system=linux-x64 ;;
  Linux-aarch64) system=linux-arm64 ;;
  Darwin-x86_64) system=macos-x64 ;;
  Darwin-arm64) system=macos-arm64 ;;
  *) echo "there's no mise here for $(uname -sm)" >&2; exit 1 ;;
esac
file=mise-v$version-$system.tar.gz
sum=$(sed -n "s/  $file\$//p" scripts/mise.sums)
[ -n "$sum" ] || { echo "scripts/mise.sums doesn't have $file" >&2; exit 1; }
curl -fsSL --retry 3 -o "$RUNNER_TEMP/$file" "https://github.com/jdx/mise/releases/download/v$version/$file"
[ "$(openssl dgst -sha256 -r "$RUNNER_TEMP/$file" | cut -d ' ' -f 1)" = "$sum" ] || { echo "$file isn't the one that was expected" >&2; exit 1; }
tar -xzf "$RUNNER_TEMP/$file" -C "$RUNNER_TEMP"
mise=$RUNNER_TEMP/mise/bin/mise
export MISE_LOCKED=1 MISE_TRUSTED_CONFIG_PATHS="$PWD"
"$mise" install "$@"
"$mise" bin-paths "$@" >> "$GITHUB_PATH"
