#!/bin/sh
set -eu
cd "$(dirname "$0")/.."

part=${1:-}
[ $# = 0 ] || shift
case $part in
  rest) set -- --workspace --exclude meh-app --exclude meh-app-web "$@" ;;
  app) set -- -p meh-app -p meh-app-web "$@" ;;
  *) echo 'usage: nextest.sh rest|app [what cargo nextest run takes]. The app has features of its own, so the rest is tested without it, as a release is' >&2; exit 2 ;;
esac
exec cargo nextest run --locked "$@"
