#!/bin/sh
set -u

most=$1
shift
[ -n "${MEH_TESTS_GROUP:-}" ] || exec "$@"

group=$MEH_TESTS_GROUP/$$
mkdir "$group" && echo "$most" > "$group/pids.max" || exit 1
trap : HUP INT TERM
sh -c 'echo $$ > "$0/cgroup.procs" && exec "$@"' "$group" "$@"
ended=$?

if ! grep -qx 'max 0' "$group/pids.events"; then
  echo "this test wanted to run more than $most processes and threads at once. Something in it may start itself again and again" >&2
  ended=1
fi
echo 1 > "$group/cgroup.kill"
until rmdir "$group" 2> /dev/null || grep -qx 'populated 0' "$group/cgroup.events"; do sleep 0.01; done
exit $ended
