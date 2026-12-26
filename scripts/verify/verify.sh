#!/bin/sh

set -eu
cd "$(dirname "$0")/../.."

fail() { echo "$*" >&2; exit 1; }
is_mac() { [ "$(uname -s)" = Darwin ]; }
kept=${XDG_CACHE_HOME:-$HOME/.cache}/meh-dev/verify
channel=stable
if [ "$1" = nightly ]; then
  channel=nightly
  everything=app,update,windows,windows-update
  ! is_mac || everything=mac,mac-x64,mac-update
  report=$kept/nightly.verified
else
  from=$(cd "$1" && pwd)
  everything=inspect,command,app,update,windows,windows-update
  ! is_mac || everything=mac,mac-x64,mac-command,mac-update
  report=$from.verified
fi
is_nightly() { [ "$channel" = nightly ]; }
only=${2:-$everything}
if is_nightly; then
  for each in $(echo "$only" | tr , ' '); do
    case ",$everything," in *",$each,"*) ;; *) fail "of a nightly, this computer can try $everything" ;; esac
  done
fi
is_asked() { case ",$only," in *",$1,"*) ;; *) return 1 ;; esac; }
uses_macs() { is_asked mac || is_asked mac-x64 || is_asked mac-command || is_asked mac-update; }
uses_windows() { is_asked windows || is_asked windows-update; }
uses_vms() { is_asked command || is_asked app || is_asked update || uses_windows; }

mkdir -p "$kept"
exec 9> "$kept/lock"
perl -MFcntl=:flock -e 'exit !flock STDIN, LOCK_EX | LOCK_NB' <&9 || fail "another mise release verify runs on this computer. Wait for it"
rm -rf "$kept"/run-*
verify() {
  node scripts/verify/verify.mjs "$@" --version "$version" --commit "$commit" --channel "$channel" --keys "$MEH_RELEASE_KEYS" --nightly-keys "$MEH_NIGHTLY_KEYS" --report "$report"
}
run=$(mktemp -d "$kept/run-XXXXXX")
trap 'rm -rf "$run"' EXIT
trap 'exit 1' HUP INT TERM

if is_nightly; then
  gets() { curl -fsSL --max-time 30 -H 'Cache-Control: no-cache' -o "$run/$1-notice" "https://meh.tools/releases/$2"; }
  offers() { sed -n "s/^$2 \($3\)\$/\1/p" "$run/$1-notice" | grep . || fail "the $1 on offer doesn't say its $2"; }
  gets nightly nightly/notice || fail "meh.tools has no nightly on offer"
  gets release notice || fail "meh.tools didn't say which release is on offer"
  ! grep -qx 'nightly none' "$run/release-notice" || fail "nightlies are stopped, so nobody gets one"
  version=$(offers nightly version '.*')
  last=$(offers release version '.*')
  its_build=$(offers nightly build '[0-9][0-9]*')
  last_build=$(offers release build '[0-9][0-9]*')
  [ "$its_build" -gt "$last_build" ] || fail "$version is older than $last, so nobody gets it. Try the next nightly"
  name=${version%%+*}
  git ls-remote --exit-code origin "refs/tags/v$name" > "$run/tag" || fail "GitHub has no tag v$name"
  commit=$(cut -f 1 "$run/tag")
else
  [ -f "$from/build" ] || fail "$from has no finished build"
  read -r version commit < "$from/build"
  name=$version
  if [ ! -f "$from/notice" ]; then
    [ -z "${2:-}" ] || [ "$only" = inspect ] || fail "the files aren't signed yet"
    ! is_mac || fail "Linux on x64 inspects the files before signing"
    only=inspect
  elif ! is_mac && [ -z "${2:-}" ] && [ "$(gh release view "v$version" --json isDraft --jq .isDraft)" = false ]; then
    only=$only,site
  fi
fi

mkdir -p "$report"
node scripts/verify/forget.mjs "$report" "$only"
if is_asked inspect || uses_vms; then
  docker info > /dev/null 2>&1 || fail "this needs Docker, running and open to $(id -un)"
  part=''
  uses_vms || part='--target inspect'
  docker build --quiet $part --tag meh-verify scripts/verify > /dev/null
  is_nightly || git show "$commit:scripts/install.sh" > "$report/install.sh" || fail "git fetch --tags first, for $commit"
fi
if ! is_nightly; then
  if [ "$only" = inspect ]; then
    set --
    [ -f "$from/notice" ] || set -- --unsigned
    verify "$from" "$@" --installer "$report/install.sh" --only inspect
    exit
  fi
  if [ "$only" = site ]; then
    verify "$from" --only site ${3:+--site-until "$3"} ${4:+--site-notice "$4"}
    exit
  fi
fi

if uses_vms; then
  [ "$(uname -s)-$(uname -m)" = Linux-x86_64 ] || fail "the VMs need Linux on x64"
  [ -c /dev/kvm ] || fail "the VMs need /dev/kvm"
fi
if uses_macs; then
  [ "$(uname -s)-$(uname -m)" = Darwin-arm64 ] || fail "the macOS VMs need a Mac with Apple silicon"
  command -v tart > /dev/null || fail "this needs Tart: brew install openai/tools/tart"
  caffeinate -i -w $$ 9>&- &
fi

download() {
  mkdir "$run/$1"
  gh release download "v$1" --dir "$run/$1"
}
download "$name"
if is_nightly; then
  previous=$last
  download "$previous"
  cp "$run/nightly-notice" "$run/$name/notice"
  cp "$run/release-notice" "$run/$previous/notice"
else
  for file in "$from"/mehd-* "$from"/meh-*; do
    [ ! -f "$file" ] || cmp "$file" "$run/$name/$(basename "$file")" || fail "GitHub has another $(basename "$file") than $from"
  done
  cp "$from/notice" "$run/$name/notice"
  last=$(scripts/verify/previous.sh "$version")
  previous=''
  if is_asked update || is_asked windows-update || is_asked mac-update; then previous=$last; fi
  if [ -n "$previous" ]; then
    download "$previous"
    git fetch --quiet origin refs/heads/release-notice:refs/remotes/origin/release-notice
    scripts/verify/previous.sh "$previous" "$run/$previous/notice"
  fi
fi

if uses_vms; then
  has_image() {
    system=$1
    shift
    recipe=$(cat "$@" | sha256sum)
    [ -f "$kept/$system.qcow2" ] && { [ "$system" != windows ] || [ -f "$kept/windows.vars" ]; } && [ "$(cat "$kept/$system.recipe" 2> /dev/null)" = "$recipe" ] || {
      "scripts/verify/$system-image.sh"
      echo "$recipe" > "$kept/$system.recipe"
    }
  }
  has_image linux scripts/verify/linux-image.sh scripts/verify/linux-setup.yaml scripts/verify/Dockerfile .node-version
  ! uses_windows || has_image windows scripts/verify/windows-image.sh scripts/verify/windows/* scripts/verify/Dockerfile
  scripts/verify/client.sh
fi
if uses_macs; then
  scripts/verify/mac-image.sh
  scripts/verify/client.sh
fi
set -- --only "$only" --last "$last" ${previous:+--previous "$run/$previous"}
is_nightly || set -- "$@" --installer "$report/install.sh"
verify "$run/$name" "$@"
