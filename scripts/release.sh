#!/bin/sh

set -eu
here=$(dirname "$0")

public() { openssl ec -in "$1" -pubout 2> /dev/null | sed '/-----/d' | tr -d '\n'; }

check() {
  given=$(printf '%s' "$1" | tr -s '[:space:]' '\n' | sed '/^$/d')
  for one in $given; do
    printf -- '-----BEGIN PUBLIC KEY-----\n%s\n-----END PUBLIC KEY-----\n' "$one" | fold -w 64 |
      openssl ec -pubin -noout -text 2> /dev/null | grep -q prime256v1 ||
      { echo "$one isn't a public key that meh can check with" >&2; exit 1; }
  done
  [ "$(printf '%s\n' "$given" | sort -u | sed '/^$/d' | wc -l)" -ge 2 ] ||
    { echo "a release needs two different keys, so that one can replace the other" >&2; exit 1; }
  [ -z "${2:-}" ] || printf '%s\n' "$given" | grep -qxF "$(public "$2")" ||
    { echo "the private key belongs to none of these, so nothing would accept the release" >&2; exit 1; }
}

notice() {
  says=$(sed "s/^version latest$/version ${4:-}/" "$3")
  printf '%s\n' "$says" | grep -qxE 'version [0-9]+\.[0-9]+\.[0-9]+' ||
    { echo "$3 has to say which version is on offer" >&2; exit 1; }
  number='[0-9]+\.[0-9]+\.[0-9]+'
  wrong=$(printf '%s\n' "$says" | grep -vxE -e "version $number" \
    -e "agent (claude_code|codex|antigravity) $number" -e 'reports (none|https://[^ /@]+@[^ /@]+/[0-9]+)' || true)
  [ -z "$wrong" ] || { echo "meh wouldn't understand: $wrong" >&2; exit 1; }
  printf 'meh notice %s\n%s\n' "$(date +%s)" "$says" > "$2"
  signature=$(openssl dgst -sha256 -sign "$1" "$2" | openssl base64 -A)
  echo "signed $signature" >> "$2"
}

case "${1:-}" in
  --public) public "$2"; exit ;;
  --notice) shift; notice "$@"; exit ;;
  --check) check "$2" "${3:-}"; exit ;;
esac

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
    meh-windows-*.exe | meh-mac-*.dmg | meh-linux-*.tar.gz) ;;
    *) echo "$name isn't a name a release has" >&2; exit 1 ;;
  esac
  cp "$program" "$folder/$name"
  (cd "$folder" && { sha256sum "$name" 2> /dev/null || shasum -a 256 "$name"; }) >> "$list"
done
openssl dgst -sha256 -sign "$key" -out "$list.sig" "$list"
sed "s|@KEY@|$(public "$key")|" "$here/install.sh" > "$to/install"
notice "$key" "$to/notice" "$here/notice.txt" "$version"
echo "$to has mehd $version"
