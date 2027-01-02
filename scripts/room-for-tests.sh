#!/bin/sh
set -eu

case "$(uname -s)" in
  Linux) holds=/dev/shm ;;
  *) holds=/tmp ;;
esac
all="$(cd "$holds" && pwd -P)/mt-$(id -u)"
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
printf '%s\n' '[gc]' 'auto = 0' '[maintenance]' 'auto = false' \
  '[http "https://github.com/"]' 'proxy = http://127.0.0.1:1' > "$all/$PPID/gitconfig"
echo "TMPDIR=$all/$PPID" >> "$NEXTEST_ENV"
echo "GIT_CONFIG_GLOBAL=$all/$PPID/gitconfig" >> "$NEXTEST_ENV"
echo "GIT_CONFIG_NOSYSTEM=1" >> "$NEXTEST_ENV"
echo "SHELL=/bin/sh" >> "$NEXTEST_ENV"
[ "$(uname -s)" != Linux ] || printf '%s\n' USER=runner LOGNAME=runner >> "$NEXTEST_ENV"
echo "MEH_TRACES_TO=${MEH_TRACES_TO:-}" >> "$NEXTEST_ENV"
