#!/bin/sh
set -u

most=$1
ends_within=$2
shift 2
unset CLAUDE_CONFIG_DIR CODEX_HOME ZDOTDIR BASH_ENV
unset GIT_COMMON_DIR GIT_DIR GIT_INDEX_FILE GIT_PREFIX GIT_WORK_TREE
[ -n "${MEH_TESTS_GROUP:-}" ] || exec "$@"

group=$MEH_TESTS_GROUP/$$
mkdir "$group" && echo "$most" > "$group/pids.max" || exit 1
is_over=
trap 'is_over=1' HUP INT TERM
sh -c 'echo $$ > "$0/cgroup.procs" && exec "$@"' "$group" "$@"
ended=$?

if ! grep -qx 'max 0' "$group/pids.events"; then
  echo "this test wanted to run more than $most processes and threads at once. Something in it may start itself again and again" >&2
  ended=1
fi

left_something() { grep -qx 'populated 1' "$group/cgroup.events"; }
over=$(($(date +%s) + ends_within))
while [ -z "$is_over" ] && left_something && [ "$(date +%s)" -lt "$over" ]; do sleep 0.05; done
if left_something; then
  left=$(find "$group" -name cgroup.procs -exec cat {} + | paste -sd, -)
  echo "this test left these running. End what it starts, also if it's the program under test that forgets it:" >&2
  ps -o pid=,args= -p "$left" | cut -c 1-300 >&2
  [ $ended -ne 0 ] || ended=1
fi
echo 1 > "$group/cgroup.kill"
until rmdir "$group" 2> /dev/null || ! left_something; do sleep 0.01; done
exit $ended
