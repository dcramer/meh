#!/bin/sh

set -eu

fail() { echo "$*" >&2; exit 1; }

[ $# -ge 2 ] || fail 'say who the program is, such as tools.meh.mehd, and then which one to sign'
identifier=$1
shift

number() {
  printf '%b' "$(printf '\\0%03o\\0%03o\\0%03o\\0%03o' $(($1 >> 24 & 255)) $(($1 >> 16 & 255)) $(($1 >> 8 & 255)) $(($1 & 255)))"
}

is_the_identifier() {
  length=${#identifier}
  padded=$(((length + 3) / 4 * 4))
  number 0xfade0c00
  number $((20 + padded))
  number 1
  number 2
  number "$length"
  printf '%s' "$identifier"
  head -c $((padded - length)) /dev/zero
}

if [ "$(uname -s)" != Darwin ]; then
  command -v rcodesign > /dev/null || fail 'this needs the tools in mise.toml. Put mise x -- before it'
  work=$(mktemp -d)
  trap 'rm -rf "$work"' EXIT
  trap 'exit 1' INT TERM
  is_the_identifier > "$work/requirement"
  rcodesign sign --binary-identifier "$identifier" --code-requirements-file "$work/requirement" "$@" > "$work/said" 2>&1 ||
    fail "$(cat "$work/said")"
elif [ -n "${MAC_IDENTITY:-}" ]; then
  if [ -n "${MAC_KEYCHAIN:-}" ]; then
    codesign --force --options runtime --timestamp --keychain "$MAC_KEYCHAIN" --identifier "$identifier" --sign "$MAC_IDENTITY" "$@"
  else
    codesign --force --options runtime --timestamp --identifier "$identifier" --sign "$MAC_IDENTITY" "$@"
  fi
elif [ -n "${MAC_SIGN:-}" ]; then
  fail "MAC_SIGN is set, but MAC_IDENTITY isn't"
else
  codesign --force --identifier "$identifier" --requirements "=designated => identifier \"$identifier\"" --sign - "$@"
fi
