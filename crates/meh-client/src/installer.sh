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
  [ "$(id -u)" != 0 ] || fail 'run this as yourself, not root. Agents get the same rights as the user they run as'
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
  "$bin/meh" setup "$@" < /dev/null
}

place() {
  has=''
  [ ! -x "$own" ] || has=$("$own" --version 2> /dev/null | sed 's/.* //')
  mkdir -p "$bin" || fail "couldn't make $bin"
  trap 'rm -f "$own.new"' EXIT
  trap 'exit 1' INT TERM
  say "getting mehd for $name on $shown from the app"
  answer=$(curl -fsSk --pinnedpubkey "$PIN" -G --data-urlencode "has=$has" \
    -w '%{http_code}' -o "$own.new" "$FROM/mehd-$system-$chip" 2> /dev/null) || answer="failed $answer"
  case $answer in
    204) return ;;
    200) ;;
    *404) fail "the app doesn't have a mehd for $name on $shown" ;;
    *) fail "couldn't get mehd from the app. Leave the app on the page with this command, then run it again" ;;
  esac
  chmod 755 "$own.new"
  said=$("$own.new" --version 2>&1) || fail "mehd doesn't run here: $said"
  mv -f "$own.new" "$own"
}

main "$@"; exit
