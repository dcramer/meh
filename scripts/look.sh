#!/bin/sh

set -eu
cd "$(dirname "$0")/.."

fail() { echo "$*" >&2; exit 1; }

case "${1:-}" in '' | help | --help | -h) exec node scripts/look/look.mjs ;; esac
[ "$(uname -s)" = Linux ] || fail 'this needs Linux, or WSL'
if [ "${1:-}" = start ]; then
  for program in Xvfb xdotool; do command -v "$program" > /dev/null || fail 'run this first: mise setup'; done
  case " $* " in
    *' --asks '*) export MEH_SENTRY_DSN=https://meh@127.0.0.1:9/1 ;;
    *) unset MEH_SENTRY_DSN ;;
  esac
  export MEH_GITHUB_APP="${LOOK_GITHUB_APP-pretend pretend}" MEH_SENTRY_APP="${LOOK_SENTRY_APP-pretend}"
  case " $* " in *' --connectors '*) scripts/packages.sh meh-webhook-relay ;; esac
  cargo build --locked -p mehd -p meh-app -p meh-speech
  node scripts/traces.mjs --receive
  built=${CARGO_TARGET_DIR:-target}/debug
  scripts/speech-beside.sh "$built"
  shift
  set -- start "$built/meh-app" "$built/mehd" "$@"
fi
exec node scripts/look/look.mjs "$@"
