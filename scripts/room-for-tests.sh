#!/bin/sh
set -eu

case "$(uname -s)" in
  Linux) holds=/dev/shm ;;
  *) holds=/tmp ;;
esac
all="$(cd "$holds" && pwd -P)/meh-tests-$(id -u)"
mkdir -p -m 700 "$all"
[ -O "$all" ] || exit 1
[ ! -L "$all" ] || exit 1

for room in "$all"/*; do
  if [ -n "$(find "$room" -prune -mmin +60 2> /dev/null)" ] && ! kill -0 "${room##*/}" 2> /dev/null; then
    chmod -R u+rwx "$room" 2> /dev/null || true
    rm -rf "$room" || true
  fi
done

rm -rf "${all:?}/$PPID"
mkdir "$all/$PPID"
echo "TMPDIR=$all/$PPID" >> "$NEXTEST_ENV"
echo "GIT_CONFIG_GLOBAL=/dev/null" >> "$NEXTEST_ENV"
echo "SHELL=/bin/sh" >> "$NEXTEST_ENV"
