#!/bin/sh

set -eu
cd "$(dirname "$0")/.."
repo=$PWD
main=$(dirname "$(git rev-parse --path-format=absolute --git-common-dir)")
built=$repo/target/ios.noindex
shots=$repo/target/ios-shots
cache=$main/target/ios-cache.noindex
slots=$main/target/ios-slots
enough_gigabytes=30
run_minutes=10

fail() { echo "$*" >&2; exit 1; }

usage() {
  cat << 'USAGE'
./dev ios build                  build the Mac version of the iPhone app
./dev ios build --phone          only compile the iPhone version, for the simulator, to see that it still does
./dev ios run                    build it and open it in the background. It holds a run slot until you quit it
./dev ios shot <screen> <look>   build it, render one screen to target/ios-shots and quit.
                                 The screen is sidebar or thread, the look dark or light
USAGE
}

[ "$(uname -s)" = Darwin ] || fail 'the iPhone app is built on a Mac'
command -v xcodebuild > /dev/null || fail 'this needs Xcode'
command -v xcodegen > /dev/null || fail 'this needs XcodeGen: brew install xcodegen'

checkout=$(basename "$repo" | tr -c 'A-Za-z0-9-\n' '-')
bundle=tools.meh.phone.dev.$checkout
app=$built/Build/Products/Debug-maccatalyst/Meh.app

free_gigabytes() { df -Pk "$1" | awk 'END { print int($4 / 1048576) }'; }

prune() {
  [ "$(free_gigabytes "$repo")" -lt "$enough_gigabytes" ] || return 0
  git worktree list --porcelain | sed -n 's/^worktree //p' | while read -r other; do
    [ "$other" != "$repo" ] || continue
    stale=$(find "$other/target/ios.noindex" -maxdepth 0 -mtime +2 2> /dev/null || true)
    [ -z "$stale" ] || { rm -rf "$stale"; echo "deleted $stale, since space is short"; }
  done
  if [ "$(free_gigabytes "$repo")" -lt "$enough_gigabytes" ]; then
    rm -rf "$cache"
    echo "deleted the shared compilation cache, since space is short"
  fi
}

signer() {
  identity=$(security find-identity -v -p codesigning | awk '/"Apple Development: / { print $2; exit }')
  [ -n "$identity" ] || fail "there's no Apple Development certificate in the keychain. In Xcode, open
Settings > Accounts, add your Apple ID, then Manage Certificates > + > Apple Development"
  team=$(security find-certificate -Z -a -p -c 'Apple Development: ' \
    | awk -v want="$identity" '/^SHA-1 hash:/ { found = ($3 == want) } found && /BEGIN/ { keep = 1 } keep { print } /END/ { if (keep) exit }' \
    | openssl x509 -noout -subject -nameopt multiline | awk -F' = ' '/organizationalUnitName/ { print $2 }')
  [ -n "$team" ] || fail "couldn't read the team of certificate $identity"
}

take_slot() {
  pool=$1 count=$2
  shift 2
  mkdir -p "$slots"
  waited=''
  while :; do
    number=1
    while [ "$number" -le "$count" ]; do
      status=0
      lockf -k -t 0 "$slots/$pool-$number" "$@" || status=$?
      [ "$status" = 75 ] || return "$status"
      number=$((number + 1))
    done
    [ -n "$waited" ] || { echo "waiting for one of $count $pool slots"; waited=yes; }
    sleep 2
  done
}

compile() {
  log=$built/build.log
  take_slot builds 3 xcodebuild build \
    -quiet \
    -project ios/Meh.xcodeproj \
    -scheme MehMac \
    -configuration Debug \
    -destination 'platform=macOS,variant=Mac Catalyst' \
    -derivedDataPath "$built" \
    COMPILATION_CACHE_ENABLE_CACHING=YES \
    COMPILATION_CACHE_CAS_PATH="$cache" \
    SWIFT_ENABLE_PREFIX_MAPPING=YES \
    CLANG_ENABLE_PREFIX_MAPPING=YES \
    CODE_SIGN_STYLE=Manual \
    CODE_SIGN_IDENTITY="$identity" \
    DEVELOPMENT_TEAM="$team" \
    PRODUCT_BUNDLE_IDENTIFIER="$bundle" \
    INFOPLIST_KEY_CFBundleDisplayName="meh $checkout" \
    > "$log" 2>&1
}

build() {
  signer
  prune
  mkdir -p "$built"
  xcodegen generate --quiet --spec ios/project.yml
  if ! compile; then
    if grep -qiE 'compilation cache|\bCAS\b|llvm-cas' "$built/build.log"; then
      echo 'the compilation cache looks broken, so this deletes it and builds again'
      rm -rf "$cache"
      compile || { cat "$built/build.log" >&2; fail "the build failed. All of it is in $built/build.log"; }
    else
      grep -E 'error:|warning:' "$built/build.log" >&2 || cat "$built/build.log" >&2
      fail "the build failed. All of it is in $built/build.log"
    fi
  fi
  if grep -E '\bwarning:' "$built/build.log" | grep -vE 'appintentsmetadataprocessor|Metal\.xctoolchain' >&2; then
    fail 'the build has warnings. Fix them'
  fi
  codesign --verify --strict "$app" 2> /dev/null || fail "$app isn't signed properly"
}

launch() {
  minutes=$1
  shift
  said=$built/said.log
  : > "$said"
  stop_it() { pkill -f "$app/Contents/MacOS/" 2> /dev/null || true; }
  status=0
  take_slot runs 6 perl -e 'alarm(shift); exec(@ARGV) or die' "$((minutes * 60))" \
    open -g -n -W --stderr "$said" "$app" --args -ApplePersistenceIgnoreState YES "$@" || status=$?
  if [ "$status" = 142 ]; then
    stop_it
    fail "it was still running after $minutes minutes, so it was stopped"
  fi
  return "$status"
}

command=${1:-}
[ $# = 0 ] || shift
case "$command" in
  build)
    if [ "${1:-}" = --phone ]; then
      [ $# = 1 ] || fail 'build --phone takes nothing else'
      xcodegen generate --quiet --spec ios/project.yml
      mkdir -p "$built"
      take_slot builds 3 xcodebuild build -quiet -project ios/Meh.xcodeproj -scheme Meh -configuration Debug \
        -destination 'generic/platform=iOS Simulator' -derivedDataPath "$built" \
        COMPILATION_CACHE_ENABLE_CACHING=YES COMPILATION_CACHE_CAS_PATH="$cache" \
        SWIFT_ENABLE_PREFIX_MAPPING=YES CLANG_ENABLE_PREFIX_MAPPING=YES CODE_SIGNING_ALLOWED=NO \
        > "$built/phone.log" 2>&1 || { grep -E 'error:' "$built/phone.log" >&2; fail "it doesn't compile. All of it is in $built/phone.log"; }
      ! grep -E '\bwarning:' "$built/phone.log" | grep -vE 'Metal\.xctoolchain' >&2 || fail 'it has warnings. Fix them'
      echo 'the iPhone version compiles'
      exit
    fi
    [ $# = 0 ] || fail 'build takes nothing else'
    build
    echo "built $app"
    ;;
  run)
    [ $# = 0 ] || fail 'run takes nothing else'
    build
    echo "opened $app, in the background. Quit it when you're done"
    launch 720
    ;;
  shot)
    [ $# = 2 ] || fail 'shot takes a screen and a look: ./dev ios shot sidebar dark'
    screen=$1 look=$2
    case "$look" in dark | light) ;; *) fail "the look is dark or light, not $look" ;; esac
    build
    mkdir -p "$shots"
    picture=$shots/$screen-$look.png
    rm -f "$picture"
    launch "$run_minutes" -MehShot "$screen" -MehLook "$look" -MehShotTo "$picture"
    [ -s "$picture" ] || fail "no shot. The app said: $(grep -vE '^$|ApplePersistenceIgnoreState' "$said" | tail -5)"
    echo "$picture"
    ;;
  '' | help | --help | -h) usage ;;
  *) usage >&2; exit 1 ;;
esac
