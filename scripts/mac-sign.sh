#!/bin/sh

set -eu

if [ -n "${MAC_IDENTITY:-}" ]; then
  codesign --force --options runtime --timestamp --sign "$MAC_IDENTITY" "$@"
else
  codesign --force --sign - "$@"
fi
