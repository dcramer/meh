#!/bin/sh

set -eu

fail() { echo "$*" >&2; exit 1; }

[ -n "${MAC_CERTIFICATE:-}" ] || fail "MAC_CERTIFICATE isn't set"
[ -n "${MAC_CERTIFICATE_PASSWORD:-}" ] || fail "MAC_CERTIFICATE_PASSWORD isn't set"

dir=${1:-${RUNNER_TEMP:-}}
[ -n "$dir" ] || fail "say which folder to put the temporary keychain in, or set RUNNER_TEMP"
mkdir -p "$dir"
keychain="$dir/meh.keychain-db"
p12="$dir/certificate.p12"
trap 'rm -f "$p12"' EXIT

security create-keychain -p meh "$keychain"
security set-keychain-settings -lut 7200 "$keychain"
security unlock-keychain -p meh "$keychain"
if [ -n "${RUNNER_TEMP:-}" ]; then
  security list-keychains -d user -s "$keychain"
fi
(umask 077 && printf '%s' "$MAC_CERTIFICATE" | base64 --decode > "$p12")
security import "$p12" -k "$keychain" -P "$MAC_CERTIFICATE_PASSWORD" -T /usr/bin/codesign > /dev/null
rm -f "$p12"
security set-key-partition-list -S apple-tool:,apple: -s -k meh "$keychain" > /dev/null

identity=$(security find-identity -v -p codesigning "$keychain" | awk '/"Developer ID Application: / { print $2; exit }')
[ -n "$identity" ] || fail "MAC_CERTIFICATE has no valid Developer ID Application certificate"

if [ -n "${GITHUB_ENV:-}" ]; then
  echo "MAC_IDENTITY=$identity" >> "$GITHUB_ENV"
  echo "MAC_KEYCHAIN=$keychain" >> "$GITHUB_ENV"
else
  printf 'MAC_IDENTITY=%s\nMAC_KEYCHAIN=%s\n' "$identity" "$keychain"
fi

if [ -n "${APPLE_KEY:-}" ] || [ -n "${APPLE_KEY_ID:-}" ] || [ -n "${APPLE_ISSUER:-}" ] || [ -n "${APPLE_KEY_PATH:-}" ]; then
  . "$(dirname "$0")/apple-key.sh"
  apple_key_load "$dir"
  if [ -n "${GITHUB_ENV:-}" ]; then
    echo "APPLE_KEY_PATH=$apple_key_path" >> "$GITHUB_ENV"
    echo "APPLE_KEY_ID=$apple_key_id" >> "$GITHUB_ENV"
    echo "APPLE_ISSUER=$apple_issuer" >> "$GITHUB_ENV"
  fi
fi
