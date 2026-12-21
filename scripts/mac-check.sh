#!/bin/sh

set -eu
cd "$(dirname "$0")/.."

fail() { echo "$*" >&2; exit 1; }

[ -n "${MAC_IDENTITY:-}" ] || fail "MAC_IDENTITY isn't set. scripts/mac-certificate.sh says what it is"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
trap 'exit 1' INT TERM
. scripts/apple-key.sh
apple_key_load "$work" || fail "notarizing requires an App Store Connect .p8 key. docs/releasing.md says how to set it up"

echo 'int main(void) { return 0; }' | cc -x c -o "$work/program" -
scripts/mac-sign.sh tools.meh.mehd "$work/program"
scripts/mac-verify.sh --binary tools.meh.mehd "$work/program"
xcrun notarytool history --key "$apple_key_path" --key-id "$apple_key_id" --issuer "$apple_issuer" > /dev/null ||
  fail "Apple doesn't let this App Store Connect key notarize"
echo "this Mac can sign and notarize a release"
