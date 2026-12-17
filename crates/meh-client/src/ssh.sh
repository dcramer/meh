own=$HOME/.local/bin/mehd
meh=$HOME/.local/bin/meh

ended() {
  printf '%s\nmeh-ended %s\n' "$2" "$1"
  exit 0
}

role=$(own_role) device=$(own_device) gateway=$(own_gateway)
has=$([ ! -x "$own" ] || "$own" --version 2> /dev/null | sed 's/.* //')
set -- ${SSH_CONNECTION:-}
printf '\nmeh-there %s %s %s %s %s %s %s %s\n' "$(uname -s)" "$(uname -m)" "$(id -u)" "${role:--}" "${has:--}" "${3:--}" "${device:--}" "${gateway:--}"

IFS= read -r size && IFS= read -r what && IFS= read -r code && IFS= read -r more || exit 1

if [ "$size" != 0 ]; then
  if ! mkdir -p "$HOME/.local/bin" || ! cat > "$own.new"; then
    rm -f "$own.new"
    ended 1 "it couldn't save mehd in ~/.local/bin. Its disk may be full"
  elif [ "$(wc -c < "$own.new")" -ne "$size" ]; then
    rm -f "$own.new"
    ended 1 "only part of mehd arrived. Try again"
  elif ! chmod 755 "$own.new" || ! said=$("$own.new" --version 2>&1); then
    rm -f "$own.new"
    ended 1 "mehd doesn't run there: $said"
  fi
  mv -f "$own.new" "$own"
  ln -sf mehd "$meh"
fi
exec < /dev/null

own_path "${SHELL:-/bin/sh}"
export PATH
command -v git > /dev/null || ended 1 "it needs git. Install that there, then try again"
if [ ! -x "$own" ]; then
  installer=$(curl -fsSL https://meh.tools/install) || ended 1 "couldn't download meh there"
  said=$(printf '%s\n' "$installer" | sh 2>&1)
  [ -x "$own" ] || ended 1 "$said"
fi
[ -e "$meh" ] || ln -s mehd "$meh"
echo 'meh-placed'

attempt() {
  said=$("$meh" "$@" 2>&1)
  status=$?
  case $status-$said in
    0-*) ;;
    *"couldn't start mehd"*)
      if said=$("$meh" start 2>&1); then status=0; else status=1; fi
      ;;
  esac
}

be_gateway() {
  set -- setup gateway "$@"
  attempt "$@"
  [ "$status" != 0 ] || case $said in
    *https://*) ;;
    *) attempt "$@" ;;
  esac
}

case $what in
  code)
    attempt setup code
    [ "$status" = 0 ] || be_gateway
    ;;
  gateway)
    set -- --code "$code"
    [ -z "$more" ] || set -- "$@" --leave
    be_gateway "$@"
    ;;
  join | rejoin)
    leave=''
    [ "$what" = join ] || leave=--leave
    for address in $more; do
      attempt setup join "$address" --code "$code" $leave
      [ "$status" = 4 ] || break
    done
    [ "$status" != 0 ] || printf 'meh-device %s\n' "$(own_device)"
    ;;
esac
ended "$status" "$said"
