#!/bin/sh

set -eu
cd "$(dirname "$0")/.."

command -v node > /dev/null || {
  echo "building the app takes Node $(cat .node-version), and there's no node in PATH. Put mise x -- before it" >&2
  exit 1
}
scripts/packages.sh web/conversation
exec node web/conversation/build.mjs "$@"
