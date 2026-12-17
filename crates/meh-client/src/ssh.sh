own=$HOME/.local/bin/mehd
meh=$HOME/.local/bin/meh
config=${MEH_HOME:-$HOME/.meh}/meh.json

ended() {
  printf '%s\nmeh-ended %s\n' "$2" "$1"
  exit 0
}

role=$(sed -n 's/.*"role": *"\([a-z]*\)".*/\1/p' "$config" 2> /dev/null | head -n 1)
has=$([ ! -x "$own" ] || "$own" --version 2> /dev/null | sed 's/.* //')
set -- ${SSH_CONNECTION:-}
printf '\nmeh-there %s %s %s %s %s %s\n' "$(uname -s)" "$(uname -m)" "$(id -u)" "${role:--}" "${has:--}" "${3:--}"

IFS= read -r size && IFS= read -r what && IFS= read -r code && IFS= read -r more || exit 1

if [ "$size" != 0 ]; then
  mkdir -p "$HOME/.local/bin"
  cat > "$own.new"
  if [ "$(wc -c < "$own.new")" -ne "$size" ] || ! chmod 755 "$own.new" || ! "$own.new" --version > /dev/null 2>&1; then
    rm -f "$own.new"
    ended 1 "couldn't put mehd there"
  fi
  mv -f "$own.new" "$own"
  ln -sf mehd "$meh"
fi
exec < /dev/null

path=$("${SHELL:-/bin/sh}" -lic 'printf "\nmeh-path:%s\n" "$PATH"' 2> /dev/null | sed -n 's/^meh-path://p' | tail -n 1)
[ -z "$path" ] || PATH=$path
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
      said=$("$meh" start 2>&1)
      status=$?
      ;;
    *) return ;;
  esac
}

case $what in
  code) attempt setup code ;;
  gateway)
    set -- setup gateway --code "$code"
    [ -z "$more" ] || set -- "$@" --leave
    attempt "$@"
    [ "$status" != 0 ] || case $said in
      *https://*) ;;
      *) attempt "$@" ;;
    esac
    ;;
  join)
    for address in $more; do
      attempt setup join "$address" --code "$code"
      [ "$status" = 4 ] || break
    done
    ;;
esac
ended "$status" "$said"
