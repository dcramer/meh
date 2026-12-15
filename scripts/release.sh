#!/bin/sh
# Puts a release together: scripts/release.sh <key.pem> <folder> <mehd-system-chip>...
# The apps scripts/package.sh makes can follow, so their checksums are signed too.
# .github/workflows/release.yml does all of this.
#
# Build the programs first, with the public key inside, or they'll never update:
#
#   MEH_RELEASE_KEY=$(scripts/release.sh --public key.pem) cargo build --release -p mehd
#
# The folder is what https://meh.tools/releases serves, and its `install` is what
# https://meh.tools/install serves. Make a key once, and keep it somewhere safe:
#
#   openssl ecparam -name prime256v1 -genkey -noout -out key.pem
#
# meh.tools sends both to GitHub Releases (web/site/vercel.json), so put all of it in one
# release, with a v before the version in its tag:
#
#   gh release create v0.1.0 <folder>/install <folder>/latest <folder>/0.1.0/*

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
# Last, because this is what makes everyone take it.
echo "$version" > "$to/latest"
echo "$to has mehd $version"
