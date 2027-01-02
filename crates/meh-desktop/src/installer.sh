say() { printf 'meh: %s\n' "$*"; }
fail() { printf 'meh: %s\n' "$*" >&2; exit 1; }

main() {
  case "$(uname -s)" in
    Linux) system=linux name=Linux ;;
    Darwin) system=darwin name=macOS ;;
    *) fail 'mehd runs on Linux and macOS. On Windows, run this inside WSL' ;;
  esac
  case "$(uname -m)" in
    x86_64 | amd64) chip=x64 shown=x86-64 ;;
    arm64 | aarch64) chip=arm64 shown=ARM ;;
    *) fail "there's no mehd for $(uname -m)" ;;
  esac
  [ "$(id -u)" != 0 ] || fail 'run this as yourself, not root. Agents have the same permissions as the user they run as'
  command -v git > /dev/null || fail 'this needs git. Install it, then run this again'

  bin=$HOME/.local/bin
  own=$bin/mehd
  case "$(own_role)" in
    gateway | worker) [ -x "$own" ] || place ;;
    *) place ;;
  esac
  ln -sf mehd "$bin/meh"
  case ":$PATH:" in
    *":$bin:"*) ;;
    *) say "to type meh in a terminal, add $bin to your PATH" ;;
  esac
  "$bin/meh" setup "$@" < /dev/null || exit
  [ -z "$shows" ] || [ "$1" != join ] || printf '\nBack to the app.\n'
}

place() {
  has=''
  [ ! -x "$own" ] || has=$("$own" --version 2> /dev/null | sed 's/.* //')
  mkdir -p "$bin" || fail "couldn't make $bin"
  trap 'stop; rm -f "$own.new" "$own.about"' EXIT
  trap 'exit 1' HUP INT TERM
  what="meh for $name on $shown"
  [ -n "$shows" ] || say "getting mehd for $name on $shown from the app"
  packed=''
  ! curl -V | grep -q libz || packed=--compressed
  follow "$what" "$own.new" "$own.about" mehd-size -fsSk $packed --pinnedpubkey "$PIN" \
    -G --data-urlencode "has=$has" "$FROM/mehd-$system-$chip" 2> /dev/null
  came=$?
  answer=$(sed -n 's/^HTTP[^ ]* \([0-9]*\).*/\1/p' "$own.about" 2> /dev/null | tail -n 1)
  [ "$came$answer" != 0204 ] || return 0
  if [ "$answer" = 404 ]; then
    fail "the app doesn't have a mehd for $name on $shown"
  elif [ "$came$answer" != 0200 ]; then
    broke "$what"
    fail "couldn't get mehd from the app. Leave the app on the page with this command, then run it again"
  fi
  chmod 755 "$own.new"
  said=$("$own.new" --version 2>&1) || fail "mehd doesn't run here: $said"
  mv -f "$own.new" "$own"
  got "Downloaded $what"
}

main "$@"; exit
