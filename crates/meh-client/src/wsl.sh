# Runs inside WSL, for meh's Windows app: sh -s -- <action> <mehd or -> <more or ->
#
#   is-gateway        whether this system is one already
#   wants <version>   which mehd the app should bring, if any
#   place <size>      put the one it brought where it belongs
#   up <code>         make this system the gateway
#   keep              start mehd, and keep WSL from stopping under it

running() { pgrep -x -u "$(id -u)" mehd > /dev/null; }

# The app has a mehd with it, so nothing has to be downloaded.
wants() {
  if [ -x "$own" ]; then
    # It updates itself while it runs, once no thread needs it.
    running && return
    has=$("$own" --version 2> /dev/null | sed 's/.* //')
    [ "$has" != "$1" ] || return 0
    [ "$(printf '%s\n%s\n' "$has" "$1" | sort -V | tail -n 1)" = "$1" ] || return 0
  fi
  case $(uname -m) in
    x86_64) echo mehd-linux-x64 ;;
    aarch64) echo mehd-linux-arm64 ;;
  esac
}

place() {
  # All of it arrived, and it runs here.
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
  cd || exit 1
  own=$HOME/.local/bin/mehd
  if [ "$what" = is-gateway ]; then
    grep -q '"role": *"gateway"' "${MEH_HOME:-$HOME/.meh}/meh.json" 2> /dev/null
    return
  fi
  case $what in
    wants) wants "$more"; return ;;
    place) place "$more"; return ;;
  esac
  # Agents get the PATH mehd starts with. This shell's is bare, so ask your own for the
  # one your terminal has.
  shell=${SHELL:-$(getent passwd "$(id -u)" | cut -d : -f 7)}
  path=$(timeout 10 "$shell" -lic 'printf "\nmeh-path:%s\n" "$PATH"' 2> /dev/null |
    sed -n 's/^meh-path://p' | tail -n 1)
  [ -z "$path" ] || PATH=$path
  [ "$mehd" != - ] || mehd=$own

  case $what in
    up)
      if [ ! -x "$mehd" ]; then
        installer=$(curl -fsSL https://meh.tools/install) || {
          echo "couldn't download meh for WSL" >&2
          exit 1
        }
        printf '%s\n' "$installer" | sh -s -- --gateway --code "$more"
        return
      fi
      # Only one that's running answers this. Setting it up again would restart it, and
      # stop its threads.
      "$mehd" code 2> /dev/null || "$mehd" gateway --code "$more"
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
