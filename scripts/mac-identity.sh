mac_identity_load() {
  mac_identity_dir=$1
  export MAC_SIGN=1
  if [ -z "${MAC_IDENTITY:-}" ] && [ -n "${MAC_CERTIFICATE:-}" ]; then
    mac_identity_said=$(scripts/mac-certificate.sh "$mac_identity_dir")
    MAC_IDENTITY=$(printf '%s\n' "$mac_identity_said" | sed -n 's/^MAC_IDENTITY=//p')
    MAC_KEYCHAIN=$(printf '%s\n' "$mac_identity_said" | sed -n 's/^MAC_KEYCHAIN=//p')
    export MAC_KEYCHAIN
  elif [ -z "${MAC_IDENTITY:-}" ]; then
    MAC_IDENTITY=$(security find-identity -v -p codesigning | awk '/"Developer ID Application: / { print $2; exit }')
  fi
  [ -n "$MAC_IDENTITY" ] || fail "no Developer ID Application certificate in the keychain. docs/releasing.md says how to install one"
  export MAC_IDENTITY
}
