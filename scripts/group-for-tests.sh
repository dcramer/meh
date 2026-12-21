#!/bin/sh
set -eu

[ "$(uname -s)" = Linux ] || exit 0

systemctl --user list-units --type=scope --plain --no-legend 'meh-tests-*.scope' 2> /dev/null | while read -r scope _; do
  run=${scope#meh-tests-}
  kill -0 "${run%.scope}" 2> /dev/null || systemctl --user --no-block stop "$scope" 2> /dev/null || true
done

scope=meh-tests-$PPID.scope
busctl --user --quiet call org.freedesktop.systemd1 /org/freedesktop/systemd1 org.freedesktop.systemd1.Manager \
  StartTransientUnit 'ssa(sv)a(sa(sv))' "$scope" fail 2 PIDs au 1 "$PPID" Delegate b true 0 2> /dev/null || exit 0

group=''
tries=0
until [ "${group##*/}" = "$scope" ]; do
  [ $tries -lt 200 ] || { echo "$scope didn't start" >&2; exit 1; }
  tries=$((tries + 1))
  sleep 0.05
  group=/sys/fs/cgroup$(sed -n 's/^0:://p' "/proc/$PPID/cgroup")
done

mkdir "$group/run"
echo "$PPID" > "$group/run/cgroup.procs"
echo +pids > "$group/cgroup.subtree_control"
echo "MEH_TESTS_GROUP=$group" >> "$NEXTEST_ENV"
