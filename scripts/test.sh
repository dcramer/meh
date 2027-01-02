#!/bin/sh

set -eu
cd "$(dirname "$0")/.."

fail() { echo "$*" >&2; exit 1; }

[ "${usage_staged:-}${usage_clean:-}" != truetrue ] || fail '--clean is about the last commit, and --staged about what is not in one yet. Take one of them'
if [ -n "${usage_name:-}" ]; then
  [ -z "${usage_staged:-}${usage_clean:-}" ] || fail 'give a name, --staged or --clean, not two of them'
  none_found=4
  rest=0
  scripts/nextest.sh rest "$usage_name" || rest=$?
  case $rest in 0 | "$none_found") ;; *) exit $rest ;; esac
  app=0
  scripts/nextest.sh app "$usage_name" || app=$?
  [ $app != $none_found ] || exit $rest
  exit $app
fi
case "$*" in '' | --staged) ;; *) fail 'mise test --help says what it takes' ;; esac
[ "${usage_clean:-}" != true ] || exec scripts/clean-clone.sh
staged=${1:-}
[ "${usage_staged:-}" != true ] || [ -n "$staged" ] || exec scripts/keep-log.sh staged scripts/test.sh --staged

unset GIT_COMMON_DIR GIT_DIR GIT_INDEX_FILE GIT_PREFIX GIT_WORK_TREE
command -v cargo-nextest > /dev/null || fail 'run it with mise: mise test'
scripts/packages.sh
[ "$(uname -s)" = Darwin ] || pkg-config --exists webkit2gtk-4.1 || fail "the app's tests need this first: mise setup"
exec node scripts/checks.mjs $staged
