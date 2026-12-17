running() {
  pid=$(cat "${MEH_HOME:-$HOME/.meh}/run/mehd.pid" 2> /dev/null) || return 1
  [ -n "$pid" ] && [ "$(cat "/proc/$pid/comm" 2> /dev/null)" = mehd ]
}

is_set_up() {
  case $(own_role) in gateway | worker) return 0 ;; esac
  return 1
}

ordered() { echo "$1" | sed 's/+.*//; s/-/~/'; }

wants() {
  brings=$(ordered "$1")
  if [ -x "$own" ]; then
    [ "$2" = renew ] || ! running || return 0
    has=$(ordered "$("$own" --version 2> /dev/null | sed 's/.* //')")
    [ "$has" != "$brings" ] || return 0
    [ "$(printf '%s\n%s\n' "$has" "$brings" | sort -V | tail -n 1)" = "$brings" ] || return 0
  fi
  case $(uname -m) in
    x86_64) echo mehd-linux-x64 ;;
    aarch64) echo mehd-linux-arm64 ;;
  esac
}

place() {
  if [ "$(wc -c < "$own.new")" -ne "$1" ] || ! chmod 755 "$own.new" || ! "$own.new" --version > /dev/null; then
    rm -f "$own.new"
    echo "couldn't put mehd into WSL" >&2
    return 1
  fi
  mv -f "$own.new" "$own"
  ln -sf mehd "$HOME/.local/bin/meh"
}

run() {
  what=$1 mehd=$2 more=$3
  [ -n "${MEH_HOME:-}" ] || unset MEH_HOME
  [ -n "${MEH_APP_HOME:-}" ] || unset MEH_APP_HOME
  cd || exit 1
  own=$HOME/.local/bin/mehd
  [ "$mehd" != - ] || mehd=$own
  if [ "$what" = stands ]; then
    [ -x "$mehd" ] && is_set_up && echo "$(own_role) $(own_device)"
    return
  fi
  case $what in
    wants | renew) wants "$more" "$what"; return ;;
    place) place "$more"; return ;;
  esac
  shell=${SHELL:-$(getent passwd "$(id -u)" | cut -d : -f 7)}
  own_path "$shell"
  meh=${mehd%/*}/meh
  [ ! -x "$mehd" ] || [ -e "$meh" ] || ln -s "${mehd##*/}" "$meh"

  case $what in
    up | switch)
      if [ ! -x "$mehd" ]; then
        installer=$(curl -fsSL https://meh.tools/install) || {
          echo "couldn't download meh for WSL" >&2
          exit 1
        }
        printf '%s\n' "$installer" | sh -s -- --gateway --code "$more"
        return
      fi
      leave=''
      [ "$what" = up ] || leave=--leave
      "$meh" setup code 2> /dev/null || "$meh" setup gateway --code "$more" $leave
      ;;
    again) "$meh" start > /dev/null ;;
    join)
      gateway=${more%%,*} more=${more#*,}
      code=${more%%,*} more=${more#*,}
      if [ ! -x "$mehd" ]; then
        installer=$(curl -fsSL https://meh.tools/install) || {
          echo "couldn't download meh for WSL" >&2
          exit 1
        }
        printf '%s\n' "$installer" | sh > /dev/null || exit 1
      fi
      leave=''
      [ "$(own_gateway)" != "$gateway" ] || leave=--leave
      status=1
      for address in $(echo "$more" | tr , ' '); do
        said=$("$meh" setup join "$address" --code "$code" $leave 2>&1 > /dev/null)
        status=$?
        [ "$status" = 4 ] || break
      done
      if [ "$status" != 0 ]; then
        printf '%s\n' "$said" >&2
        exit "$status"
      fi
      echo "worker $(own_device)"
      ;;
    keep)
      if ! running; then
        if [ ! -x "$mehd" ]; then
          echo "mehd isn't in WSL any more" >&2
          exit 1
        elif ! is_set_up; then
          echo "meh isn't set up in WSL any more" >&2
          exit 1
        fi
        "$meh" start > /dev/null || exit 1
      fi
      echo running
      exec 9> "${XDG_RUNTIME_DIR:-/tmp}/meh-awake-$(id -u)"
      flock -n 9 || exit 0
      while running; do sleep 20 9>&-; done
      ;;
  esac
}

run "$@" < /dev/null
