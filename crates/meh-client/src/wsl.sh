# Runs inside WSL, for meh's Windows app: sh -s -- <is-gateway|up|keep> <mehd or -> <code or ->

running() { pgrep -x -u "$(id -u)" mehd > /dev/null; }

run() {
  what=$1 mehd=$2 code=$3
  cd || exit 1
  if [ "$what" = is-gateway ]; then
    grep -q '"role": *"gateway"' "${MEH_HOME:-$HOME/.meh}/meh.json" 2> /dev/null
    return
  fi
  # Agents get the PATH mehd starts with. This shell's is bare, so ask your own for the
  # one your terminal has.
  shell=${SHELL:-$(getent passwd "$(id -u)" | cut -d : -f 7)}
  path=$(timeout 10 "$shell" -lic 'printf "\nmeh-path:%s\n" "$PATH"' 2> /dev/null |
    sed -n 's/^meh-path://p' | tail -n 1)
  [ -z "$path" ] || PATH=$path
  [ "$mehd" != - ] || mehd=$HOME/.local/bin/mehd

  case $what in
    up)
      if [ ! -x "$mehd" ]; then
        installer=$(curl -fsSL https://meh.tools/install) || {
          echo "couldn't download meh for WSL" >&2
          exit 1
        }
        printf '%s\n' "$installer" | sh -s -- --gateway --code "$code"
        return
      fi
      # Only one that's running answers this. Setting it up again would restart it, and
      # stop its threads.
      "$mehd" code 2> /dev/null || "$mehd" gateway --code "$code"
      ;;
    keep)
      running || "$mehd" start > /dev/null || exit 1
      echo running
      # One of these is enough, however often the app is opened.
      exec 9> "${XDG_RUNTIME_DIR:-/tmp}/meh-awake-$(id -u)"
      flock -n 9 || exit 0
      while running; do sleep 20 9>&-; done
      ;;
  esac
}

run "$@" < /dev/null
