#!/bin/sh

set -eu

home=${MEH_HOME:-$HOME/.meh}
pid=$(cat "$home/run/mehd.pid" 2> /dev/null || true)
running=''
[ -z "$pid" ] || running=$({ readlink "/proc/$pid/exe" || ps -ww -p "$pid" -o comm=; } 2> /dev/null || true)
running=${running% (deleted)}
case "$running" in
  /*/mehd)
    if [ ! -e "$running" ]; then
      [ -n "${1:-}" ] || { echo "the mehd that runs here was deleted from $(dirname "$running")" >&2; exit 3; }
      mkdir -p "$(dirname "$running")"
      install -m 755 "$1" "$running.back"
      mv -f "$running.back" "$running"
    fi
    ;;
esac
for program in "$HOME/.local/bin/mehd" "$running"; do
  case "$program" in /*/mehd) ;; *) continue ;; esac
  [ -f "$program" ] && [ -x "$program" ] || continue
  printf '%s\n' "$program"
  exit
done
[ ! -e "$home/meh.json" ] || echo "couldn't find a mehd here to ask what your gateway runs" >&2
exit 1
