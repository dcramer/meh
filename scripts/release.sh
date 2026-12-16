#!/bin/sh

set -eu
here=$(dirname "$0")

public() { openssl ec -in "$1" -pubout 2> /dev/null | sed '/-----/d' | tr -d '\n'; }

if [ "${1:-}" = --public ]; then
  public "$2"
  exit
fi

key=$1
to=$2
shift 2
version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' "$here/../Cargo.toml")
[ -n "$version" ] || { echo "couldn't find the version in Cargo.toml" >&2; exit 1; }

folder="$to/$version"
mkdir -p "$folder"
list="$folder/release.txt"
echo "mehd $version" > "$list"
for program in "$@"; do
  name=$(basename "$program")
  case "$name" in
    mehd-linux-x64 | mehd-linux-arm64 | mehd-darwin-x64 | mehd-darwin-arm64) ;;
    meh-windows-*.exe | meh-mac-*.dmg | meh-linux-*.deb | meh-linux-*.tar.gz) ;;
    *) echo "$name isn't a name a release has" >&2; exit 1 ;;
  esac
  cp "$program" "$folder/$name"
  (cd "$folder" && { sha256sum "$name" 2> /dev/null || shasum -a 256 "$name"; }) >> "$list"
done
openssl dgst -sha256 -sign "$key" -out "$list.sig" "$list"
sed "s|@KEY@|$(public "$key")|" "$here/install.sh" > "$to/install"
echo "$version" > "$to/latest"
echo "$to has mehd $version"
