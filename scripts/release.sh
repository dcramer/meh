#!/bin/sh

set -eu
here=$(dirname "$0")
dsn='https://[^ /@]+@[^ /@]+/[0-9]+'

public() {
  half=$(openssl ec -in "$1" -pubout 2> /dev/null | sed '/-----/d' | tr -d '\n')
  [ -n "$half" ] || { echo "there's no private key in $1" >&2; exit 1; }
  printf '%s' "$half"
}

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

built_in() {
  printf '%s' "$1" | tr '\n' ' ' | grep -qxE "$dsn|none" ||
    { echo "MEH_SENTRY_DSN has to be a DSN, or none for a meh that never reports" >&2; exit 1; }
  printf '%s' "$2" | tr '\n' ' ' | grep -qxE '[A-Za-z0-9._-]+ [0-9a-f]{40}|none' ||
    { echo "MEH_GITHUB_APP has to be a client ID and its secret, or none for a meh that can't sign in to GitHub" >&2; exit 1; }
  printf '%s' "$3" | tr '\n' ' ' | grep -qxE '[A-Za-z0-9._-]+' ||
    { echo "MEH_SENTRY_APP has to be a client ID, or none for a meh that can't sign in to Sentry" >&2; exit 1; }
}

notice_says() {
  says=$(sed "s/^version latest$/version ${2:-}/" "$1")
  printf '%s\n' "$says" | grep -qxE 'version [0-9]+\.[0-9]+\.[0-9]+' ||
    { echo "$1 has to say which version is on offer" >&2; exit 1; }
  [ -n "${MEH_BUILD:-}" ] || { echo "MEH_BUILD has to say which build that version is" >&2; exit 1; }
  number='[0-9]+\.[0-9]+\.[0-9]+'
  wrong=$(printf '%s\n' "$says" | grep -vxE -e "version $number" \
    -e "agent (claude_code|codex|antigravity) $number" -e "command [a-z0-9-]+ $number" -e "reports (none|$dsn)" -e 'nightly none' || true)
  [ -z "$wrong" ] || { echo "meh wouldn't understand: $wrong" >&2; exit 1; }
  printf '%s\nbuild %s\n' "$says" "$MEH_BUILD"
}

notice() {
  text=$(notice_says "$3" "${4:-}")
  printf 'meh notice %s\n%s\n' "$(date +%s)" "$text" > "$2"
  sign_notice "$1" "$2"
}

sign_notice() {
  openssl dgst -sha256 -sign "$1" -out "$2.sig" "$2"
  signature=$(openssl base64 -A -in "$2.sig")
  rm "$2.sig"
  echo "signed $signature" >> "$2"
}

case "${1:-}" in
  --public) public "$2"; exit ;;
  --notice) shift; notice "$@"; exit ;;
  --notice-says) notice_says "$2" "${3:-}"; exit ;;
  --built-in) built_in "$2" "$3" "$4"; exit ;;
  --check) check "$2" "${3:-}"; exit ;;
esac

built_for=stable
if [ "${1:-}" = --nightly ]; then built_for=nightly; shift; fi
key=$1
to=$2
shift 2

if [ "$built_for" = nightly ]; then
  MEH_VERSION=$("$here/version.sh")
  MEH_BUILD=$("$here/version.sh" --build)
  case "$MEH_VERSION" in
    *.changed) echo "commit first. A nightly is built from a commit" >&2; exit 1 ;;
    *-dev.*) ;;
    *) echo "$MEH_VERSION is a release, so it isn't a nightly" >&2; exit 1 ;;
  esac
  check "${MEH_NIGHTLY_KEYS:-}" "$key"
  MEH_BUILT_FOR=nightly
  export MEH_VERSION MEH_BUILD MEH_BUILT_FOR
  mkdir -p "$to"
  "$here/set.sh" "$to" "$@"
  cp "$@" "$to/"
  openssl dgst -sha256 -sign "$key" -out "$to/release.txt.sig" "$to/release.txt"
  printf 'meh nightly %s\nversion %s\nbuild %s\n' "$(date +%s)" "$MEH_VERSION" "$MEH_BUILD" > "$to/notice"
  sign_notice "$key" "$to/notice"
  echo "$to has the nightly $MEH_VERSION"
  exit
fi

version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' "$here/../Cargo.toml")
[ -n "$version" ] || { echo "couldn't find the version in Cargo.toml" >&2; exit 1; }

MEH_VERSION=$version
MEH_BUILD=${MEH_BUILD:-$("$here/version.sh" --build)}
MEH_BUILT_FOR=stable
MEH_RELEASE_KEYS=${MEH_RELEASE_KEYS:-$(public "$key")}
export MEH_VERSION MEH_BUILD MEH_BUILT_FOR MEH_RELEASE_KEYS

folder="$to/$version"
mkdir -p "$folder"
list="$folder/release.txt"
"$here/set.sh" "$folder" "$@"
cp "$@" "$folder/"
openssl dgst -sha256 -sign "$key" -out "$list.sig" "$list"
sed "s|@KEY@|$(public "$key")|" "$here/install.sh" > "$to/install"
notice "$key" "$to/notice" "${MEH_NOTICE:-$here/notice.txt}" "$version"
echo "$to has mehd $version"
