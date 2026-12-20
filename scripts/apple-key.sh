apple_key_load() {
  apple_key_dir=$1
  apple_key_id=${APPLE_KEY_ID:-}
  if [ -z "$apple_key_id" ]; then
    apple_key_id=$(git config meh.appleKey 2> /dev/null || true)
  fi
  apple_issuer=${APPLE_ISSUER:-}
  if [ -z "$apple_issuer" ]; then
    apple_issuer=$(git config meh.appleIssuer 2> /dev/null || true)
  fi
  apple_key_path=${APPLE_KEY_PATH:-}

  if [ -z "$apple_key_id" ] && [ -z "$apple_issuer" ] && [ -z "$apple_key_path" ] && [ -z "${APPLE_KEY:-}" ]; then
    return 1
  fi
  [ -n "$apple_key_id" ] || fail "set APPLE_KEY_ID or run: git config meh.appleKey <key ID>"
  [ -n "$apple_issuer" ] || fail "set APPLE_ISSUER or run: git config meh.appleIssuer <issuer ID>"

  if [ -n "$apple_key_path" ]; then
    [ -f "$apple_key_path" ] || fail "there's no $apple_key_path"
  elif [ -n "${APPLE_KEY:-}" ]; then
    mkdir -p "$apple_key_dir"
    apple_key_path="$apple_key_dir/AuthKey_$apple_key_id.p8"
    (
      umask 077
      case "$APPLE_KEY" in
        *'BEGIN PRIVATE KEY'*) printf '%s\n' "$APPLE_KEY" > "$apple_key_path" ;;
        *) printf '%s' "$APPLE_KEY" | base64 --decode > "$apple_key_path" ;;
      esac
    )
  else
    apple_key_path="$HOME/.appstoreconnect/private_keys/AuthKey_$apple_key_id.p8"
    [ -f "$apple_key_path" ] || fail "there's no $apple_key_path"
  fi
  return 0
}
