#!/bin/sh

set -eu

of=${1-$(uname -s) $(uname -m)}
case "$of" in
  'Linux x86_64') echo linux-x64 ;;
  'Linux aarch64') echo linux-arm64 ;;
  'Darwin x86_64') echo darwin-x64 ;;
  'Darwin arm64') echo darwin-arm64 ;;
  *) echo "there's no mehd for $of" >&2; exit 1 ;;
esac
