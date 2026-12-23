shows=''
[ ! -t 1 ] || case "${TERM:-dumb}" in dumb | linux) ;; *) shows=yes ;; esac
getting=''

mark() {
  turn=$(((${turn:-0} + 1) % 10))
  case $turn in
    0) printf '⠋' ;; 1) printf '⠙' ;; 2) printf '⠹' ;; 3) printf '⠸' ;; 4) printf '⠼' ;;
    5) printf '⠴' ;; 6) printf '⠦' ;; 7) printf '⠧' ;; 8) printf '⠇' ;; 9) printf '⠏' ;;
  esac
}

bar() {
  at=0
  printf '\n  '
  while [ "$at" -lt 28 ]; do
    if [ $((at * 100)) -lt $(($1 * 28)) ]; then printf '━'; else printf '─'; fi
    at=$((at + 1))
  done
  printf '  %s%%\033[K\033[1A' "$1"
}

arrived() {
  [ -f "$1" ] && [ -f "$2" ] || return 0
  total=$(tr -d '\r' < "$2" | tr '[:upper:]' '[:lower:]' | sed -n "s/^$3: *\([0-9][0-9]*\)\$/\1/p" | tail -n 1)
  [ "${total:-0}" -gt 0 ] || return 0
  part=$(($(wc -c < "$1") * 100 / total))
  [ "$part" -le 100 ] || part=100
  echo "$part"
}

follow() {
  label=$1 to=$2 headers=$3 size=$4
  shift 4
  curl -D "$headers" -o "$to" "$@" &
  getting=$!
  part=''
  while [ -n "$shows" ] && kill -0 "$getting" 2> /dev/null; do
    part=$(arrived "$to" "$headers" "$size")
    printf '\r'
    mark
    printf ' Downloading %s\033[K' "$label"
    [ -z "$part" ] || bar "$part"
    sleep 0.1
  done
  came=0
  wait "$getting" || came=$?
  getting=''
  [ -z "$shows" ] || printf '\r\033[J'
  return "$came"
}

stop() {
  [ -n "$getting" ] || return 0
  kill "$getting" 2> /dev/null || :
  [ -z "$shows" ] || printf '\r\033[J'
}

got() { [ -z "$shows" ] || printf '\033[32m✓\033[0m %s\n' "$1"; }

broke() { [ -z "$shows" ] || printf '\033[31m✗\033[0m Downloading %s%s\n' "$1" "${part:+  stopped at $part%}"; }
