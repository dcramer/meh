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
seconds_to_send=1800
oldest_ios=$(sed -n 's/^    iOS: "\(.*\)"$/\1/p' ios/project.yml)

fail() { echo "$*" >&2; exit 1; }
[ -n "$oldest_ios" ] || fail "ios/project.yml doesn't say which iOS the app needs"

usage() {
  cat << 'USAGE'
mise ios build                  build the Mac version of the iPhone app
mise ios build --phone          only compile the iPhone version, for the simulator, to see that it still does
mise ios run                    build it and open it in the background. It holds a run slot until you quit it
mise ios sim                    build the iPhone version and open it in this checkout's own simulator. It pairs
                                with the gateway from mise ios look start, if one is running
mise ios sim stop               shut that simulator down
mise ios qa                     tap through everything a person does, in that simulator, against a fresh
                                throwaway gateway, with a screenshot of every step in target/ios-qa/shots
mise ios device                 build it for the iPhone connected to this Mac, install it and open it
mise ios testflight team        build the iPhone app from a commit of main, upload it to TestFlight, and give it to the
                                team once Apple has processed it. Nobody else gets it, and Apple doesn't review it
mise ios testflight beta        the same for everybody in Beta, as the nightly job does
mise ios invite <email ...>     add one or more testers to the external TestFlight group (default: Beta; --list shows who's in it)
mise ios uitest [Test ...]      run the XCUITests, which swipe, turn the iPad, fold the Duo and run Apple's
                                accessibility audit, against a fresh throwaway gateway. Pass one or more classes
                                or methods, such as LayoutTests or ThreadTests/testAThreadIsRenamedPinnedAndArchived
  --on iphone|ipad|duo          for sim, sim stop, qa and uitest: which simulator. An iPhone 17 Pro, an iPad mini
                                or an iPhone Duo. Each is the checkout's own
mise ios look start             start a throwaway gateway with pretend agents and threads, for shots.
                                It never touches your own meh. mise ios look stop ends it
  --browser                     with the browser extension on. It needs Chrome
  --simulator                   with the iOS Simulator extension on. Its phone counts as one of the two that may run
mise ios shot <screen> <look>   build it, render one screen to target/ios-shots and quit. The screen is
                                pair, lock, locked, sidebar, jump, thread, live, overview, things, thing, changes, files, requests, page, page-step,
                                page-pick, page-thread, new, limits, settings, profiles, profile, devices,
                                device, connectors, connector, skills, skill-source, extensions, extension,
                                speech, about, credits, licenses or notifications, the look dark or light. All but pair, locked, requests and the page need mise ios look start first
  --thread words                the thread whose title has these words, for thread, live, overview, things, thing, changes and files
  --typed words                 what's typed in Jump to anything, in a new thread or in licenses
  --say words                   send these in the thread first, as if typed, then take the shot
  --opens Model/Effort          the thread's menu, open at this page. '' is the menu itself
  --name name                   the picture's name, instead of <screen>-<look>
  --size 890x626                the window's size in points, instead of an iPhone's. It must fit this screen
  --text accessibility2         the text size of the system: xSmall, small, medium, large, xLarge, xxLarge, xxxLarge or accessibility1 to 5
  --mock [scenario]             use in-memory mock data (typical, empty, offline, suspended, error, crowd, long, sign-ins, accounts, parts, permissions, spaces), no gateway needed
USAGE
}

case "${1:-}" in '' | help | --help | -h) usage; exit ;; esac
[ "$(uname -s)" = Darwin ] || fail 'the iPhone app is built on a Mac'
command -v xcodebuild > /dev/null || fail 'this needs Xcode'
command -v xcodegen > /dev/null || fail 'this needs the tools in mise.toml. Put mise x -- before it'

checkout=$(basename "$repo" | tr -c 'A-Za-z0-9-\n' '-')
bundle=tools.meh.phone.dev.$checkout
app=$built/Build/Products/Debug-maccatalyst/Meh.app
phone_app=$built/Build/Products/Debug-iphonesimulator/Meh.app
simulator="meh $checkout"
device=iPhone-17-Pro
word=phone
simulator_gigabytes=10

free_gigabytes() { df -Pk "$repo" | awk 'END { print int($4 / 1048576) }'; }

prune() {
  [ "$(free_gigabytes)" -lt "$enough_gigabytes" ] || return 0
  git worktree list --porcelain | sed -n 's/^worktree //p' | while read -r other; do
    [ "$other" != "$repo" ] || continue
    stale=$(find "$other/target/ios.noindex" -maxdepth 0 -mtime +2 2> /dev/null || true)
    [ -z "$stale" ] || { rm -rf "$stale"; echo "deleted $stale, since space is short"; }
  done
  if [ "$(free_gigabytes)" -lt "$enough_gigabytes" ]; then
    scripts/ios-cache.sh prune "$slots/cache.lock" "$slots/cache.stamp" "$cache"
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

app_store() {
  key_dir=$(mktemp -d)
  trap 'rm -rf "$key_dir"' EXIT
  . scripts/apple-key.sh
  apple_key_load "$key_dir" || fail "set up the App Store Connect .p8 key first (docs/releasing.md)"
  APPLE_KEY_ID=$apple_key_id APPLE_ISSUER=$apple_issuer APPLE_KEY_PATH=$apple_key_path
  export APPLE_KEY_ID APPLE_ISSUER APPLE_KEY_PATH
}

give_entitlements() {
  for bundle in "$1"/PlugIns/*.appex "$1"; do
    name=$(basename "${bundle%.*}")
    wanted=ios/$name/$name.entitlements
    [ -f "$wanted" ] || fail "there's no $wanted, so the export couldn't sign $name with what it needs"
    sed "s/\$(AppIdentifierPrefix)/$team./g" "$wanted" > "$release/$name.entitlements"
    codesign --force --sign - --entitlements "$release/$name.entitlements" "$bundle" 2> "$release/codesign.log" ||
      { cat "$release/codesign.log" >&2; fail "couldn't give $name its entitlements"; }
  done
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

cached_xcodebuild() {
  log=$1
  shift
  mkdir -p "$slots"
  seen="$log.cache-stamp"
  rm -f "$seen"
  if take_slot builds 3 scripts/ios-cache.sh shared "$slots/cache.lock" --record "$slots/cache.stamp" "$seen" -- xcodebuild "$@" > "$log" 2>&1; then
    rm -f "$seen"
    return 0
  fi
  stamp=$(cat "$seen" 2> /dev/null || echo none)
  rm -f "$seen"
  if ! grep 'error:' "$log" | grep -qiE 'compilation cache|\bCAS\b|llvm-?cas'; then
    return 1
  fi
  scripts/ios-cache.sh replace "$slots/cache.lock" "$slots/cache.stamp" "$cache" "$stamp"
  next_is_bundle=''
  for arg in "$@"; do
    if [ -n "$next_is_bundle" ]; then
      rm -rf "$arg"
      break
    fi
    [ "$arg" != -resultBundlePath ] || next_is_bundle=yes
  done
  take_slot builds 3 scripts/ios-cache.sh shared "$slots/cache.lock" -- xcodebuild "$@" > "$log" 2>&1
}

compile() {
  cached_xcodebuild "$built/build.log" build \
    -quiet \
    -project ios/Meh.xcodeproj \
    -scheme MehMac \
    -configuration Debug \
    -destination 'platform=macOS,variant=Mac Catalyst' \
    -derivedDataPath "$built" \
    -packageAuthorizationProvider netrc \
    COMPILATION_CACHE_ENABLE_CACHING=YES \
    COMPILATION_CACHE_CAS_PATH="$cache" \
    SWIFT_ENABLE_PREFIX_MAPPING=YES \
    CLANG_ENABLE_PREFIX_MAPPING=YES \
    CODE_SIGN_STYLE=Manual \
    CODE_SIGN_IDENTITY="$identity" \
    DEVELOPMENT_TEAM="$team" \
    MEH_BUNDLE="$bundle" \
    INFOPLIST_KEY_CFBundleDisplayName="meh $checkout" \
    MEH_PHONE_LIBRARY="$library"
}

compile_rust() {
  target=$1
  log_dir=$2
  shift 2
  rustup target add "$target"
  crates=${CARGO_TARGET_DIR:-$repo/target}/$target
  cargo_flags=CARGO_TARGET_$(echo "$target" | tr 'a-z-' 'A-Z_')_RUSTFLAGS
  tmp_log=$(mktemp)
  status=0
  env IPHONEOS_DEPLOYMENT_TARGET="$oldest_ios" "$cargo_flags=--cfg=oldest_ios=\"$oldest_ios\"" cargo rustc --locked --quiet "$@" -p meh-phone --lib --crate-type staticlib --target "$target" \
    > "$tmp_log" 2>&1 || status=$?
  mkdir -p "$log_dir"
  mv "$tmp_log" "$log_dir/rust.log"
  [ "$status" = 0 ] || { cat "$log_dir/rust.log" >&2; fail "meh-phone doesn't build for $target"; }
}

rust_for() {
  compile_rust "$1" "$built" --profile ios-dev
  library=$crates/ios-dev
}

make_project() {
  node scripts/phone-icons.mjs ios
  scripts/pages.sh >&2
  MEH_NAME=${MEH_NAME:-$(scripts/version.sh --name)}
  MEH_BUILD=$(scripts/version.sh --build)
  MEH_NAME=$MEH_NAME MEH_BUILD=$MEH_BUILD xcodegen generate --quiet --spec ios/project.yml
}

build() {
  signer
  rust_for aarch64-apple-ios-macabi
  node scripts/traces.mjs --receive
  prune
  make_project
  if ! compile; then
    grep -E 'error:|warning:' "$built/build.log" >&2 || cat "$built/build.log" >&2
    fail "the build failed. All of it is in $built/build.log"
  fi
  if grep -E '\bwarning:' "$built/build.log" | grep -vE 'appintentsmetadataprocessor|Metal\.xctoolchain' >&2; then
    fail 'the build has warnings. Fix them'
  fi
  codesign --verify --strict "$app" 2> /dev/null || fail "$app isn't signed properly"
}

phone_xcodebuild() {
  log=$1
  action=$2
  shift 2
  cached_xcodebuild "$log" "$action" -quiet -project ios/Meh.xcodeproj -scheme Meh -configuration Debug \
    -derivedDataPath "$built" -packageAuthorizationProvider netrc "$@" \
    COMPILATION_CACHE_ENABLE_CACHING=YES COMPILATION_CACHE_CAS_PATH="$cache" \
    SWIFT_ENABLE_PREFIX_MAPPING=YES CLANG_ENABLE_PREFIX_MAPPING=YES ARCHS=arm64 \
    CODE_SIGN_STYLE=Manual CODE_SIGN_IDENTITY="$identity" DEVELOPMENT_TEAM="$team" \
    MEH_BUNDLE="$bundle" INFOPLIST_KEY_CFBundleDisplayName="meh $checkout" \
    MEH_PHONE_LIBRARY="$library"
}

real_phone() {
  xcrun devicectl list devices --json-output "$built/devices.json" > /dev/null 2>&1 || fail "couldn't list devices"
  phone=$(node -e '
    const { result } = JSON.parse(require("fs").readFileSync(process.argv[1], "utf8"));
    const real = result.devices.filter((one) => one.hardwareProperties?.reality !== "simulated"
      && one.hardwareProperties?.platform === "iOS" && one.connectionProperties?.pairingState === "paired");
    if (real.length === 1) console.log(real[0].hardwareProperties.udid);
    else console.error(real.length ? "more than one phone is connected" : "no paired phone is connected");' "$built/devices.json")
  [ -n "$phone" ] || fail "connect one iPhone by cable or Wi-Fi, unlock it and trust this Mac"
}

team_profile() {
  for found in "$HOME/Library/Developer/Xcode/UserData/Provisioning Profiles"/*.mobileprovision; do
    said=$(security cms -D -i "$found" 2> /dev/null) || continue
    [ "$(echo "$said" | plutil -extract Entitlements.application-identifier raw -o - - 2> /dev/null)" = "$team.*" ] || continue
    echo "$said" | plutil -extract ProvisionedDevices json -o - - 2> /dev/null | grep -q "$phone" || continue
    basename "$found" .mobileprovision
    return
  done
}

phone_ready() {
  signer
  rust_for aarch64-apple-ios-sim
  node scripts/traces.mjs --receive
  prune
  make_project
}

phone_build() {
  phone_ready
  phone_xcodebuild "$built/phone.log" build -destination 'generic/platform=iOS Simulator' \
    || { grep -E 'error:' "$built/phone.log" >&2; fail "it doesn't compile. All of it is in $built/phone.log"; }
  ! grep -E '\bwarning:' "$built/phone.log" | grep -vE 'appintentsmetadataprocessor|Metal\.xctoolchain' >&2 || fail 'it has warnings. Fix them'
}

look_start() {
  cargo build --locked --quiet -p mehd -p meh-phone --bin mehd --bin meh-phone-seed
  host=${CARGO_TARGET_DIR:-$repo/target}/debug
  node scripts/ios-look.mjs start "$host/mehd" "$host/meh-phone-seed" "$@"
}

drop_left_simulators() {
  checkouts=$(git worktree list --porcelain | sed -n 's/^worktree .*\///p' | tr -c 'A-Za-z0-9-\n' '-')
  xcrun simctl list devices --json | node -e '
    const { devices } = JSON.parse(require("fs").readFileSync(0, "utf8"));
    const kept = new Set(process.argv[1].split("\n"));
    for (const { name, state, udid } of Object.values(devices).flat()) {
      const checkout = /^meh ([A-Za-z0-9-]+)(?: ipad| duo)?$/.exec(name)?.[1];
      if (checkout && state === "Shutdown" && !kept.has(checkout)) console.log(udid);
    }' "$checkouts" | while read -r left; do
    if xcrun simctl delete "$left"; then echo "deleted a simulator whose checkout is gone"; fi
  done
}

invitation() {
  curl --noproxy "*" -fsS "$(cat "$look_at/invitations")"
}

own_simulator() {
  drop_left_simulators >&2
  [ "$(free_gigabytes)" -ge "$simulator_gigabytes" ] || fail "a simulator needs $simulator_gigabytes GiB free"
  udid=$(simulator_id)
  [ -n "$udid" ] || udid=$(new_simulator)
  if ! xcrun simctl list devices booted | grep -q "$udid"; then
    [ "$(booted_simulators)" -lt 2 ] || fail "two meh simulators are running already. mise ios sim stop, in another checkout, ends one"
    show_keyboard
    xcrun simctl boot "$udid"
  fi
  xcrun simctl bootstatus "$udid" > /dev/null
  for setting in ApplicationAccessibilityEnabled AccessibilityEnabled AutomationEnabled; do
    xcrun simctl spawn "$udid" defaults write com.apple.Accessibility "$setting" -bool true
  done
}

show_keyboard() {
  keyboard=$HOME/Library/Developer/CoreSimulator/Devices/$udid/data/Library/Preferences/com.apple.keyboard.preferences.plist
  [ -f "$keyboard" ] || return 0
  for setting in HardwareKeyboardLastSeen AutomaticMinimizationEnabled; do
    plutil -replace "$setting" -bool false "$keyboard"
  done
}

simulator_id() {
  xcrun simctl list devices available --json | node -e '
    const { devices } = JSON.parse(require("fs").readFileSync(0, "utf8"));
    const found = Object.values(devices).flat().find((one) => one.name === process.argv[1]);
    if (found) console.log(found.udid);' "$simulator"
}

booted_simulators() {
  xcrun simctl list devices booted --json | node -e '
    const { devices } = JSON.parse(require("fs").readFileSync(0, "utf8"));
    console.log(Object.values(devices).flat().filter((one) => one.name.startsWith("meh ")).length);'
}

new_simulator() {
  runtime=$(xcrun simctl list runtimes available --json | node -e '
    const { runtimes } = JSON.parse(require("fs").readFileSync(0, "utf8"));
    const ios = runtimes.filter((one) => one.platform === "iOS" && Number(one.version.split(".")[0]) >= 26);
    const newest = ios.sort((a, b) => a.version.localeCompare(b.version, undefined, { numeric: true })).at(-1);
    if (newest) console.log(newest.identifier);')
  [ -n "$runtime" ] || fail "there's no iOS 26 simulator. In Xcode, open Settings > Components and get iOS"
  xcrun simctl create "$simulator" "com.apple.CoreSimulator.SimDeviceType.$device" "$runtime"
}

pick_simulator() {
  case "$1" in
    iphone) ;;
    ipad) simulator="$simulator ipad" device=iPad-mini-A17-Pro word=iPad ;;
    duo) simulator="$simulator duo" device=iPhone-Duo ;;
    *) fail "--on takes iphone, ipad or duo, not $1" ;;
  esac
}

launch() {
  minutes=$1
  shift
  said=$built/said.log
  : > "$said"
  status=0
  take_slot runs 6 perl -e 'alarm(shift); exec(@ARGV) or die' "$((minutes * 60))" \
    open -g -n -W --env "MEH_TRACES_TO_FILE=$repo/target/traces-to" --stderr "$said" "$app" --args -ApplePersistenceIgnoreState YES "$@" || status=$?
  if [ "$status" = 142 ]; then
    pkill -f "$app/Contents/MacOS/" 2> /dev/null || true
    fail "it was still running after $minutes minutes, so it was stopped"
  fi
  return "$status"
}

command=$1
shift
case "$command" in
  build)
    if [ "${1:-}" = --phone ]; then
      [ $# = 1 ] || fail 'build --phone takes nothing else'
      phone_build
      echo 'the iPhone version compiles'
      exit
    fi
    [ $# = 0 ] || fail 'build takes nothing else'
    build
    echo "built $app"
    ;;
  run)
    [ $# = 0 ] || fail 'run takes nothing else'
    . scripts/built-in.sh
    build
    echo "opened $app, in the background. Quit it when you're done"
    launch 720
    ;;
  sim)
    if [ "${1:-}" = --on ]; then
      [ $# -ge 2 ] || fail '--on needs iphone, ipad or duo'
      pick_simulator "$2"
      shift 2
    fi
    if [ "${1:-}" = stop ]; then
      [ $# = 1 ] || fail 'sim stop takes nothing else'
      udid=$(simulator_id)
      [ -n "$udid" ] || fail "there's no simulator called $simulator"
      xcrun simctl shutdown "$udid" 2> /dev/null || true
      echo "shut down $simulator"
      exit
    fi
    [ $# = 0 ] || fail 'sim takes nothing else, or stop'
    phone_build
    own_simulator
    xcrun simctl install "$udid" "$phone_app"
    open -g -a Simulator --args -CurrentDeviceUDID "$udid" 2> /dev/null ||
      echo "this Xcode has no Simulator app to show it in, so see it with: xcrun simctl io $udid screenshot <file>"
    look_at=$(node scripts/ios-look.mjs where)
    if [ -s "$look_at/invitations" ]; then
      set -- -MehPair "$(invitation)"
    fi
    SIMCTL_CHILD_MEH_TRACES_TO_FILE="$repo/target/traces-to" \
      xcrun simctl launch --terminate-running-process "$udid" "$bundle" "$@" > /dev/null
    echo "running in the simulator called $simulator. mise ios sim stop shuts it down"
    ;;
  qa)
    if [ "${1:-}" = --on ]; then
      [ $# -ge 2 ] || fail '--on needs iphone, ipad or duo'
      pick_simulator "$2"
      shift 2
    fi
    [ $# = 0 ] || fail 'qa takes nothing else, or --on'
    phone_build
    own_simulator
    xcrun simctl install "$udid" "$phone_app"
    node scripts/ios-look.mjs stop > /dev/null
    look_start
    look_at=$(node scripts/ios-look.mjs where)
    qa=$repo/target/ios-qa
    rm -rf "$qa"
    status=0
    SIMCTL_CHILD_MEH_TRACES_TO_FILE="$repo/target/traces-to" \
      node scripts/ios-qa.mjs "$udid" "$bundle" "$(invitation)" "$qa" "$word" || status=$?
    node scripts/ios-look.mjs stop > /dev/null
    [ "$status" = 0 ] || fail "QA found trouble. The screens are in $qa/shots"
    echo "QA passed. The screens are in $qa/shots"
    ;;
  device)
    [ $# = 0 ] || fail 'device takes nothing else'
    . scripts/built-in.sh
    signer
    mkdir -p "$built"
    real_phone
    profile=$(team_profile)
    [ -n "$profile" ] || fail "there's no team profile for $team.* that lists this phone. In Xcode, open any app
project, choose this phone and build once, so Xcode makes one"
    rust_for aarch64-apple-ios
    prune
    make_project
    on_device=$repo/target/ios-device.noindex
    cached_xcodebuild "$on_device.log" build -quiet -project ios/Meh.xcodeproj -scheme Meh -configuration Debug \
      -destination 'generic/platform=iOS' -derivedDataPath "$on_device" -packageAuthorizationProvider netrc \
      COMPILATION_CACHE_ENABLE_CACHING=YES COMPILATION_CACHE_CAS_PATH="$cache" \
      SWIFT_ENABLE_PREFIX_MAPPING=YES CLANG_ENABLE_PREFIX_MAPPING=YES ARCHS=arm64 \
      CODE_SIGN_STYLE=Automatic CODE_SIGN_IDENTITY="Apple Development" DEVELOPMENT_TEAM="$team" \
      MEH_BUNDLE="$bundle" INFOPLIST_KEY_CFBundleDisplayName="meh $checkout" MEH_PHONE_LIBRARY="$library" \
      || { grep -E 'error:' "$on_device.log" >&2; fail "it doesn't build for a phone. All of it is in $on_device.log"; }
    xcrun devicectl device install app --device "$phone" "$on_device/Build/Products/Debug-iphoneos/Meh.app" > "$built/install.log" 2>&1 \
      || { tail -5 "$built/install.log" >&2; fail "couldn't install it. Is the phone unlocked, with Developer Mode on?"; }
    xcrun devicectl device process launch --device "$phone" "$bundle" > "$built/launch.log" 2>&1 \
      || { tail -5 "$built/launch.log" >&2; fail "it's installed, but didn't open. Unlock the phone and open meh $checkout"; }
    echo "it's on the phone, as meh $checkout. To pair it, use Add device on your computer"
    ;;
  testflight)
    case "$*" in team | beta) to=$1 ;; *) fail "say who it's for: mise ios testflight team, or beta for everybody" ;; esac
    version=${MEH_VERSION:-$(scripts/version.sh)}
    MEH_VERSION=$version
    export MEH_VERSION
    case "$version" in
      *.changed) fail 'commit first. What testers get is built from a commit' ;;
      *-dev.*) MEH_BUILT_FOR=nightly ;;
      *) MEH_BUILT_FOR=stable ;;
    esac
    git merge-base --is-ancestor HEAD refs/remotes/origin/main ||
      fail "this isn't on GitHub's main, and testers couldn't go on from it. Push it, or git fetch"
    if [ "$to" = team ]; then
      nightlies=$(gh run list --workflow nightly.yml --limit 5 --json status --jq '[.[] | select(.status != "completed")] | length') ||
        fail "couldn't ask GitHub if a nightly is being made"
      [ "$nightlies" = 0 ] || fail "a nightly is being made. Apple takes no lower build number after a higher one, so this could keep it from everybody in Beta. Run it again once that's done"
    fi
    . scripts/built-in.sh
    [ -n "${MEH_SENTRY_DSN:-}" ] || fail "this build couldn't report to Sentry. Sign in with gh auth login, so it can read the DSN from GitHub.
Or go without, with MEH_SENTRY_DSN=none"
    team=GYRQ5A56S5
    MEH_NAME=${version%%-*}
    MEH_BUILD=$(scripts/version.sh --build)
    apple_build=$MEH_BUILD
    [ "$MEH_BUILT_FOR" = nightly ] || apple_build=$MEH_BUILD.1
    app_store
    already=$(node scripts/ios-testflight.mjs has "$MEH_NAME" "$apple_build" "$to") || fail "couldn't ask Apple which builds it has"
    if [ "$to" = beta ] && [ "$already" = newer ]; then
      echo "TestFlight already has a newer build than $MEH_NAME ($apple_build), so Beta keeps it"
      exit 0
    fi
    if [ "$already" != yes ]; then
      release=$repo/target/ios-release.noindex
      rm -rf "$release"
      mkdir -p "$release"
      compile_rust aarch64-apple-ios "$release" --release
      library=$crates/release
      make_project
      take_slot builds 3 xcodebuild archive -quiet -project ios/Meh.xcodeproj -scheme Meh -configuration Release \
        -destination 'generic/platform=iOS' -archivePath "$release/Meh.xcarchive" -derivedDataPath "$release/derived" \
        -packageAuthorizationProvider netrc ARCHS=arm64 CODE_SIGNING_ALLOWED=NO DEVELOPMENT_TEAM="$team" AppIdentifierPrefix="$team." \
        CURRENT_PROJECT_VERSION="$apple_build" MEH_BUNDLE=tools.meh.phone MEH_PHONE_LIBRARY="$library" \
        > "$release/archive.log" 2>&1 || { grep -E 'error:' "$release/archive.log" >&2; fail "it doesn't archive. All of it is in $release/archive.log"; }
      give_entitlements "$release/Meh.xcarchive/Products/Applications/Meh.app"
      if [ "$MEH_SENTRY_DSN" != none ]; then
        scripts/upload-symbols.sh "$release/Meh.xcarchive/dSYMs" ||
          fail "Sentry didn't get the debug files, so nothing was uploaded to Apple. Sign in with: mise x -- sentry auth login"
      fi
      cat > "$release/upload.plist" << PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>method</key><string>app-store-connect</string>
  <key>destination</key><string>upload</string>
  <key>teamID</key><string>$team</string>
  <key>signingStyle</key><string>automatic</string>
  <key>manageAppVersionAndBuildNumber</key><false/>
</dict>
</plist>
PLIST
      echo "sending build $apple_build to Apple"
      status=0
      perl -e 'alarm shift; exec @ARGV or die "no $ARGV[0]: $!\n"' "$seconds_to_send" \
        xcodebuild -exportArchive -archivePath "$release/Meh.xcarchive" -exportOptionsPlist "$release/upload.plist" \
        -exportPath "$release/export" -allowProvisioningUpdates \
        -authenticationKeyPath "$APPLE_KEY_PATH" -authenticationKeyID "$APPLE_KEY_ID" -authenticationKeyIssuerID "$APPLE_ISSUER" > "$release/upload.log" 2>&1 || status=$?
      [ "$status" != 142 ] || fail "it was still being sent after $((seconds_to_send / 60)) minutes. Run it again: it isn't sent twice"
      [ "$status" = 0 ] || { grep -iE 'error' "$release/upload.log" >&2; fail "the upload failed. All of it is in $release/upload.log"; }
    fi
    echo "Apple has build $apple_build. It processes it first, in about 15 minutes"
    node scripts/ios-testflight.mjs offer "$MEH_NAME" "$apple_build" "$to"
    ;;
  invite)
    app_store
    node scripts/ios-invite.mjs "$@"
    ;;
  uitest)
    if [ "${1:-}" = --on ]; then
      [ $# -ge 2 ] || fail '--on needs iphone, ipad or duo'
      pick_simulator "$2"
      shift 2
    fi
    count=$#
    while [ "$count" -gt 0 ]; do
      case "$1" in
        -*) fail "don't know $1. mise ios says what there is" ;;
      esac
      set -- "$@" "-only-testing:MehUITests/$1"
      shift
      count=$((count - 1))
    done
    phone_ready
    own_simulator
    node scripts/ios-look.mjs stop > /dev/null
    look_start --browser
    look_at=$(node scripts/ios-look.mjs where)
    out=$repo/target/ios-uitest
    rm -rf "$out"
    mkdir -p "$out/shots" "$out/homes"
    status=0
    TEST_RUNNER_MEH_TRACES_TO_FILE="$repo/target/traces-to" \
      TEST_RUNNER_MEH_INVITATIONS=$(cat "$look_at/invitations") TEST_RUNNER_MEH_HOMES=$out/homes \
      TEST_RUNNER_MEH_SHOTS=$out/shots phone_xcodebuild "$out/test.log" test -destination "id=$udid" \
      -resultBundlePath "$out/result.xcresult" "$@" || status=$?
    node scripts/ios-look.mjs stop > /dev/null
    grep -E "Test (Case|case) .*(passed|failed|skipped)|error:|XCTAssert" "$out/test.log" || true
    [ "$status" = 0 ] || fail "the UI tests failed. All of it is in $out/test.log, and $out/result.xcresult opens in Xcode"
    echo "the UI tests passed. The screens are in $out/shots"
    ;;
  look)
    case "${1:-}" in
      start)
        shift
        look_start "$@"
        ;;
      stop) exec node scripts/ios-look.mjs stop ;;
      *) fail 'look takes start or stop' ;;
    esac
    ;;
  shot)
    [ $# -ge 2 ] || fail 'shot takes a screen and a look: mise ios shot sidebar dark'
    screen=$1 look=$2
    shift 2
    case "$look" in dark | light) ;; *) fail "the look is dark or light, not $look" ;; esac
    name=$screen-$look
    mock=''
    count=$#
    while [ "$count" -gt 0 ]; do
      case "$1" in
        --mock)
          if [ "$count" -ge 2 ] && [ "${2#-}" = "$2" ]; then
            mock=$2
            shift 2
            count=$((count - 2))
          else
            mock=typical
            shift 1
            count=$((count - 1))
          fi
          continue
          ;;
        --thread | --typed | --say | --opens | --name | --size | --text) [ "$count" -ge 2 ] || fail "$1 needs words after it" ;;
        *) fail "don't know $1. mise ios says what there is" ;;
      esac
      flag=$1 value=$2
      shift 2
      count=$((count - 2))
      case "$flag" in
        --thread) set -- "$@" -MehShotThread "$value" ;;
        --opens) set -- "$@" -MehShotOpens "$value" ;;
        --typed) set -- "$@" -MehShotTyped "$value" ;;
        --say) set -- "$@" -MehShotSay "$value" ;;
        --size) set -- "$@" -MehShotSize "$value" ;;
        --text) set -- "$@" -MehShotText "$value" ;;
        --name) name=$value ;;
      esac
    done
    owner=you
    case "$screen" in
      locked) owner=someone_else mock=${mock:-typical} ;;
      overview | things | thing | changes | files)
        case "$screen $*" in
          *-MehShotThread* | changes* | files*) ;;
          *) set -- "$@" -MehShotThread 'Renew sessions' ;;
        esac
        set -- "$@" -MehShotPanel "$screen"
        screen=panel
        ;;
      requests)
        set -- "$@" -MehShotPanel own:slow-requests
        screen=panel mock=${mock:-typical}
        ;;
      page | page-step | page-pick | page-thread)
        [ "$screen" = page ] || set -- "$@" -MehShotTaps "${screen#page-}"
        set -- "$@" -MehShotPanel sentry
        screen=page mock=${mock:-typical}
        ;;
    esac
    set -- -MehShot "$screen" -MehLook "$look" -MehOwner "$owner" "$@"
    look_at=$(node scripts/ios-look.mjs where)
    if [ -n "$mock" ]; then
      phone=$look_at/mock
      rm -rf "$phone"
      set -- "$@" -MehMock "$mock" -MehMockInstant YES
    elif [ "$screen" = pair ]; then
      phone=$look_at/unpaired
      rm -rf "$phone"
    else
      [ -s "$look_at/invitations" ] || fail 'start a gateway to look at first: mise ios look start'
      phone=$look_at/phone
    fi
    build
    [ "$phone" != "$look_at/phone" ] || set -- "$@" -MehPair "$(invitation)"
    mkdir -p "$shots"
    picture=$shots/$name.png
    rm -f "$picture"
    launch "$run_minutes" -MehHome "$phone" -MehShotTo "$picture" "$@"
    [ -s "$picture" ] || fail "no shot. The app said: $(grep -vE '^$|ApplePersistenceIgnoreState' "$said" | tail -5)"
    echo "$picture"
    ;;
  *) usage >&2; exit 1 ;;
esac
