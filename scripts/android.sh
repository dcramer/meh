#!/bin/sh

set -eu
cd "$(dirname "$0")/.."
unset JAVA_HOME
export ANDROID_HOME=${ANDROID_HOME:-$HOME/Android/Sdk}
export PATH="$ANDROID_HOME/platform-tools:$ANDROID_HOME/emulator:$ANDROID_HOME/cmdline-tools/latest/bin:$PATH"
apk=$PWD/android/app/build/outputs/apk/debug/app-debug.apk
shots=$PWD/target/android-shots
app=tools.meh.phone.dev

fail() { echo "$*" >&2; exit 1; }

usage() {
  cat << 'USAGE'
mise android build                  build a debug APK for the emulator
  --abi arm64-v8a                   build for a phone instead
mise android lint                   check the debug app
mise android shot <screen> <look>   build it, render a screen to target/android-shots and quit.
                                    Use pair, sidebar, jump, reachability, thread, new, settings, themes, limits,
                                    profiles, profile, devices, device, connectors, connector, skills, skill-source,
                                    extensions, extension, notifications, speech, words, about, credits, licenses,
                                    live, overview, things, thing, changes, files, requests, graph, graph-page, hours,
                                    page, page-step, page-pick, page-thread, lock, locked, parts or all.
                                    parts draws every part an extension has, usual, long, empty and failed, and fails
                                    if its words aren't there.
                                    The look is dark, light or both
  --mock <scenario>                 typical (default), empty, offline, suspended, error, crowd, long, sign-ins, accounts, parts, permissions or spaces
  --thread words                    the thread whose title has these words
  --typed words                     what's typed in a new thread, a thread or a search, but not sent
  --types words                     the same, while the keyboard is up
  --says words                      what meh hears of you, while it listens
  --opens Model/Effort              the menu of a new thread or a thread, and the lists to open in it.
                                    '' is the menu itself, 'Device/All devices' the full screen
  --say words                       send these in the thread before the shot
  --size 890x626                    the screen size in dp, instead of a Pixel 8's
  --text 2.0                        the system font scale, instead of the default 1.0
USAGE
}

build() {
  scripts/android-rust.sh "$1"
  android/gradlew -p android -Pabi="$1" :app:assembleDebug
  echo "built $apk"
}

device() { timeout 90 adb -s "$serial" "$@"; }

cleanup() {
  if [ -n "${pid:-}" ] && kill -0 "$pid" 2>/dev/null; then
    if [ -z "${serial:-}" ] || ! device emu kill >/dev/null 2>&1; then
      kill "$pid" 2>/dev/null || true
    fi
    wait "$pid" || true
  fi
  rm -rf "$work"
}

boot() {
  work=$(mktemp -d /tmp/meh-android.XXXXXX)
  trap cleanup EXIT
  trap 'exit 1' HUP INT TERM
  export ANDROID_AVD_HOME="$work"
  name=$(basename "$work")
  echo no | avdmanager --silent create avd --name "$name" --device pixel_8 \
    --package 'system-images;android-36;google_apis;x86_64'
  adb start-server
  emulator -avd "$name" -no-window -no-snapshot -no-audio -no-boot-anim -no-metrics -gpu software \
    -report-console "unix:$work/console" >"$work/log" 2>&1 &
  pid=$!
  port=$(timeout 30 nc -lU "$work/console") || { grep -v androidboot "$work/log" >&2; fail "the emulator didn't start"; }
  serial=emulator-$port
  timeout 150 adb -s "$serial" wait-for-device logcat -b events -m 1 -s uc_finish_user_boot || {
    grep -v androidboot "$work/log" >&2
    fail "the emulator didn't boot"
  }
  device shell wm dismiss-keyguard
  device shell cmd connectivity airplane-mode enable
  device shell settings put global window_animation_scale 0
  device shell settings put global transition_animation_scale 0
  if [ -n "$size" ]; then
    device shell wm size "${size%x*}dpx${size#*x}dp"
  fi
  if [ -n "$text" ]; then
    device shell settings put system font_scale "$text"
  fi
}

quoted() { printf "'%s'" "$(printf %s "$1" | sed "s/'/'\\\\''/g")"; }

capture() {
  shown=$screen
  case "$screen" in
    overview | things | thing | changes | files)
      shown=panel
      set -- "$@" --es MehShotPanel "$screen"
      ;;
    requests)
      shown=panel
      set -- "$@" --es MehShotPanel own:slow-requests
      ;;
    graph)
      shown=panel
      set -- "$@" --es MehShotPanel graph
      ;;
    graph-page | hours)
      shown=page
      set -- "$@" --es MehShotPanel "${screen%-page}"
      ;;
    page) set -- "$@" --es MehShotPanel sentry ;;
    page-step | page-pick | page-thread)
      shown=page
      set -- "$@" --es MehShotPanel sentry --es MehShotTaps "${screen#page-}"
      ;;
    parts)
      shown=panel
      set -- "$@" --es MehShotPanel own:every-part --es MehShotTaps "$(quoted "$part")"
      ;;
  esac
  file=$shots/$screen${part:+-$(echo "$part" | tr -d ',' | tr ' ' '-')}-$look.png
  device shell pm clear "$app" >/dev/null
  device logcat -c
  if [ "$look" = dark ]; then night=yes; else night=no; fi
  device shell cmd uimode night "$night" >/dev/null
  device shell am start -S -W -n "$app/tools.meh.phone.MainActivity" --es MehShot "$shown" --es MehLook "$look" \
    --es MehMock "$(quoted "$scenario")" "$@"
  if ! device logcat -e ready -m 1 -s MehShot; then
    device logcat -d -s MehShot AndroidRuntime chromium libc >&2
    device exec-out screencap -p > "$file" || true
    fail "no shot of $screen in $look, but $file"
  fi
  device exec-out screencap -p > "$work/shot.png"
  [ -s "$work/shot.png" ] || fail "the emulator didn't take a picture"
  mv "$work/shot.png" "$file"
  echo "$file"
}

draw_parts() {
  density=$(device shell wm density | tr -dc '0-9\n' | tail -1)
  node scripts/parts.mjs > "$work/parts"
  while read -r part <&3; do
    capture "$@"
    : > "$work/drawn"
    before=''
    while :; do
      device shell uiautomator dump /data/local/tmp/drawn.xml >/dev/null
      now=$(device exec-out cat /data/local/tmp/drawn.xml)
      printf %s "$now" >> "$work/drawn"
      if missing=$(node scripts/parts.mjs "$part" "$density" < "$work/drawn" 2>&1); then break; fi
      [ "$now" != "$before" ] || fail "$missing. See $file"
      before=$now
      device shell input swipe 500 1500 500 600 300
    done
  done 3< "$work/parts"
}

command=${1:-}
[ $# = 0 ] || shift
case "$command" in
  build)
    if [ $# = 0 ]; then
      build x86_64
    else
      [ $# = 2 ] && [ "$1" = --abi ] || fail 'build takes only --abi'
      build "$2"
    fi
    ;;
  lint)
    [ $# = 0 ] || fail 'lint takes no options'
    android/gradlew -p android :app:lintDebug
    ;;
  shot)
    [ $# -ge 2 ] || fail 'shot takes a screen and a look'
    all="pair sidebar thread new settings themes limits devices device profiles profile connectors connector skills skill-source extensions extension notifications speech words about credits licenses live overview things thing changes files requests graph graph-page hours page page-step page-pick page-thread lock locked"
    case "$1" in
      all) screens=$all ;;
      jump | reachability | parts) screens=$1 ;;
      *" "* | '') fail "give one screen" ;;
      *)
        case " $all " in
          *" $1 "*) screens=$1 ;;
          *) fail "don't know the screen $1" ;;
        esac
        ;;
    esac
    case "$2" in
      both) looks="dark light" ;;
      dark | light) looks=$2 ;;
      *) fail "don't know the look $2" ;;
    esac
    shift 2
    size='' text='' part='' mock=''
    count=$#
    while [ "$count" -gt 0 ]; do
      [ "$count" -ge 2 ] || fail "$1 needs words after it"
      flag=$1 value=$2
      shift 2
      count=$((count - 2))
      case "$flag" in
        --mock) mock=$value ;;
        --thread) set -- "$@" --es MehShotThread "$(quoted "$value")" ;;
        --typed) set -- "$@" --es MehShotTyped "$(quoted "$value")" ;;
        --types) set -- "$@" --es MehShotTypes "$(quoted "$value")" ;;
        --says) set -- "$@" --es MehSays "$(quoted "$value")" ;;
        --opens) set -- "$@" --es MehShotOpens "$(quoted "$value")" ;;
        --say)
          [ "$screens" = thread ] || fail '--say needs a thread shot'
          set -- "$@" --es MehShotSay "$(quoted "$value")"
          ;;
        --size)
          echo "$value" | grep -Eq '^[0-9]+x[0-9]+$' || fail 'give a size like 890x626'
          size=$value
          ;;
        --text)
          case "$value" in *[!0-9.]* | '' | .* | *. | *.*.*) fail 'give a font scale between 0 and 5, like 2.0' ;; esac
          awk -v v="$value" 'BEGIN { exit !(v + 0 > 0 && v + 0 <= 5) }' || fail 'give a font scale between 0 and 5, like 2.0'
          text=$value
          ;;
        *) fail "don't know $flag. mise android says what there is" ;;
      esac
    done
    build x86_64
    mkdir -p "$shots"
    boot
    device install "$apk" || fail "couldn't install the APK on $serial"
    for look in $looks; do
      for screen in $screens; do
        case "$screen" in
          reachability) scenario=${mock:-offline} ;;
          parts | hours) scenario=${mock:-parts} ;;
          *) scenario=${mock:-typical} ;;
        esac
        case "$screen" in
          parts) draw_parts "$@" ;;
          *) capture "$@" ;;
        esac
      done
    done
    ;;
  '' | help | --help | -h) usage ;;
  *) usage >&2; exit 1 ;;
esac
