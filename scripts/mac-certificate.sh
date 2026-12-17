#!/bin/sh

set -eu

keychain="$RUNNER_TEMP/meh.keychain-db"
security create-keychain -p meh "$keychain"
security set-keychain-settings -lut 7200 "$keychain"
security unlock-keychain -p meh "$keychain"
security list-keychains -d user -s "$keychain"
echo "$CERTIFICATE" | base64 --decode > "$RUNNER_TEMP/certificate.p12"
security import "$RUNNER_TEMP/certificate.p12" -k "$keychain" -P "$PASSWORD" -T /usr/bin/codesign
rm "$RUNNER_TEMP/certificate.p12"
security set-key-partition-list -S apple-tool:,apple: -s -k meh "$keychain" > /dev/null
identity=$(security find-identity -v -p codesigning "$keychain" | sed -n 's/.*"\(.*\)"/\1/p' | head -n 1)
echo "MAC_IDENTITY=$identity" >> "$GITHUB_ENV"
if [ -n "${APPLE_ID:-}" ]; then
  xcrun notarytool store-credentials meh --keychain "$keychain" \
    --apple-id "$APPLE_ID" --team-id "$APPLE_TEAM" --password "$APPLE_PASSWORD"
  echo "MAC_NOTARY=--keychain-profile meh --keychain $keychain" >> "$GITHUB_ENV"
fi
