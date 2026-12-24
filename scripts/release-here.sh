#!/bin/sh

set -eu
cd "$(dirname "$0")/.."

fail() { echo "$*" >&2; exit 1; }
usage() {
  echo "mise release verify <folder>                  on Linux on x64: inspect what's in the folder. Once there's a draft of it, also install,
                                              use and update that in throwaway VMs, which can't reach anything. Once it's published,
                                              also check meh.tools. Add inspect, command, app, update, windows,
                                              windows-update or site to run only that
                                              On a Mac: install, use and update the draft's Mac apps. That puts mac.json in
                                              <folder>.verified, and offer needs it there. Add mac, mac-x64, mac-command or
                                              mac-update to run only that
mise release verify nightly                   the same with the nightly on offer: use it, and update to it from the last release. Add
                                              app, update, windows, windows-update, mac, mac-x64 or mac-update to run only that
mise release ready <folder>                   before you publish: do both records say that exactly this draft works?
mise release offer <folder>                   once it's published, on main as GitHub has it: push the notice that was verified, have
                                              GitHub give the iPhone app to Beta, wait for meh.tools, and check the site. If it was
                                              stopped, run it again

The Release and Notice workflows do the rest. Only when GitHub can't run them, do it here:
mise release mac <folder>                     on a Mac: every mehd and both Mac apps, signed, into an empty folder
mise release apps <folder>                    with Docker: the Linux app, and on x64 the Windows app, from those mehds
scripts/release-here.sh draft <folder> <key>  sign what's in the folder and make a draft of it on GitHub
mise release says                             what the next would sign, and if it could
scripts/release-here.sh notice <key>          sign what scripts/notice.txt says, for meh.tools
Without <key>, the last two take the key from MEH_RELEASE_KEY, as they do on GitHub"
}

step=${1:-}
to=${2:-}
case "$step" in '' | help | --help | -h) usage; exit ;; esac
case "$step-$#" in mac-2 | apps-2 | draft-[23] | verify-[23] | ready-2 | offer-2 | says-1 | notice-[12]) ;; *) usage >&2; exit 1 ;; esac

MEH_BUILT_FOR=stable
export MEH_BUILT_FOR
. scripts/keys.sh
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
trap 'exit 1' HUP INT TERM

unlock() {
  [ "${MISE_TASK_NAME:-}" != release ] || fail "nothing else runs near the key, mise neither. Run: scripts/release-here.sh $step"
  if [ -n "${1:-}" ]; then
    (umask 077 && openssl ec -in "$1" -out "$work/key.pem") || fail "couldn't read the key in $1"
  else
    [ -n "${MEH_RELEASE_KEY:-}" ] || fail "there's no key: MEH_RELEASE_KEY isn't set"
    (umask 077 && printf '%s\n' "$MEH_RELEASE_KEY" > "$work/key.pem")
  fi
  scripts/release.sh --check "$MEH_RELEASE_KEYS" "$work/key.pem"
}

if [ "$step" = verify ]; then
  rm -rf "$work"
  exec scripts/verify/verify.sh "$to" ${3:+"$3"}
fi

may_be_offered() {
  offered=$1
  [ "$(gh release view "v$offered" --json isDraft,isPrerelease --jq '"\(.isDraft) \(.isPrerelease)"')" = 'false false' ] ||
    fail "$offered isn't published as a release, so nobody could get it"
  next=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' Cargo.toml)
  [ "$next" != "$offered" ] && [ "$(printf '%s\n%s\n' "$offered" "$next" | sort -V | tail -n 1)" = "$next" ] ||
    fail "Cargo.toml says $next. It needs a version after $offered first, or what's built from now on counts as older than this release"
}
on_the_site=web/site/public/releases/notice
put_on_the_site() {
  may_be_offered "$(sed -n 's/^version //p' "$1")"
  mkdir -p web/site/public/releases
  cp "$1" "$on_the_site"
  echo "$on_the_site offers $offered. Commit it and push main, and meh.tools says so"
}

tag_on_github() { git ls-remote origin "refs/tags/v$1" "refs/tags/v$1^{}" | tail -n 1 | cut -f 1; }
is_verified() {
  [ "$(cat "$to/build")" = "$1 $(tag_on_github "$1")" ] || fail "$to is of $(cat "$to/build"), and the tag v$1 on GitHub is another commit"
  gh release view "v$1" --json assets --jq '.assets[] | "\(.digest) \(.name)"' > "$work/on-github" || fail "GitHub didn't say which files $1 has"
  before=$(scripts/verify/previous.sh "$1") || fail "GitHub didn't say which release comes before $1"
  node scripts/verify/may-offer.mjs "$(cd "$to" && pwd).verified" "$1" "$work/notice" "$work/on-github" "$before" "$step"
}
if [ "$step" = ready ] || [ "$step" = offer ]; then
  [ -f "$to/notice" ] || fail "there's no $to/notice. What the Release workflow signed has it, and so does the folder that scripts/release-here.sh draft signed"
  cp "$to/notice" "$work/notice"
  version=$(sed -n 's/^version //p' "$work/notice")
fi

if [ "$step" = ready ]; then
  is_verified "$version" || fail "so don't publish $version yet"
  echo "$version is verified"
  node scripts/verify/pictures.mjs "$to.verified"
  exit 0
fi

if [ "$step" = offer ]; then
  seconds_for_the_site=900
  seconds_between_looks=15
  seconds_for_a_look=10
  made() { sed -n '1s/^meh notice \([0-9][0-9]*\)$/\1/p' "$1"; }
  says() { sed '1d; /^build /d; $d' "$1"; }
  git fetch --quiet origin main
  main=$(git rev-parse FETCH_HEAD)
  git show "$main:$on_the_site" > "$work/on-main" 2> /dev/null || true
  is_there=''
  ! cmp -s "$work/notice" "$work/on-main" || is_there=yes
  if [ -z "$is_there" ]; then
    [ "$(git rev-parse HEAD)" = "$main" ] || fail "this isn't main as GitHub has it. Check that out, and run it again"
    git diff --quiet HEAD -- || fail "commit or put away what you changed first"
    [ "$(says "$work/notice")" = "$(sed "s/^version latest$/version $version/" scripts/notice.txt)" ] ||
      fail "scripts/notice.txt says something else by now, so sign a new one with the Notice workflow"
    [ ! -s "$work/on-main" ] || [ "$(made "$work/notice")" -gt "$(made "$work/on-main")" ] ||
      fail "meh.tools has a newer notice, which every meh would keep. Sign a new one with the Notice workflow"
  fi
  latest=$(gh release view --json tagName --jq .tagName) || fail "GitHub didn't say what the latest release is"
  [ "$latest" = "v$version" ] || fail "GitHub's latest release is $latest, so the links on meh.tools don't lead to $version. Publish it, and not as a pre-release"
  is_verified "$version" || fail "so $version isn't offered to anybody"
  may_be_offered "$version"

  if [ -z "$is_there" ]; then
    (
      export GIT_INDEX_FILE="$work/index"
      git read-tree "$main"
      git update-index --add --cacheinfo "100644,$(git hash-object -w "$work/notice"),$on_the_site"
      signs=''
      [ "$(git config --bool commit.gpgsign)" != true ] || signs=-S
      git commit-tree $signs "$(git write-tree)" -p "$main" -m "chore(release): Offer $version" > "$work/commit"
    )
    commit=$(cat "$work/commit")
    git push --quiet origin "$commit:refs/heads/main" || {
      git fetch --quiet origin main || fail "GitHub doesn't answer, so it isn't clear if main offers $version by now. Run this again once it does"
      git merge-base --is-ancestor "$commit" FETCH_HEAD ||
        fail "GitHub didn't take it, so $version isn't offered, and nothing changed here. If main moved, get it and run this again.
If only a pull request may change main, open one that puts $to/notice at $on_the_site, and run this once it's merged"
    }
    git merge --quiet --ff-only "$commit" || echo "main has it, but this checkout doesn't yet: git pull" >&2
    echo "main offers $version since $commit"
  fi
  has_phones=yes
  gh workflow run testflight.yml --ref main -f "ref=v$version" -f to=beta || {
    has_phones=''
    echo "GitHub didn't start making the iPhone app of $version for Beta. Run this again later" >&2
  }

  later="Later, check it with: mise release verify $to site"
  echo "waiting for meh.tools, at most $((seconds_for_the_site / 60)) minutes"
  end=$(($(date +%s) + seconds_for_the_site))
  until curl -fsSL --max-time "$seconds_for_a_look" -H 'Cache-Control: no-cache' -o "$work/served" https://meh.tools/releases/notice && cmp -s "$work/notice" "$work/served"; do
    now=$(made "$work/served" 2> /dev/null || true)
    [ "${now:-0}" -le "$(made "$work/notice")" ] || fail "meh.tools has a newer notice than this one by now. Look at who changed $on_the_site on main"
    [ $((end - $(date +%s))) -gt $((seconds_between_looks + seconds_for_a_look)) ] || fail "main offers $version, but after $((seconds_for_the_site / 60)) minutes meh.tools still doesn't. Vercel says why, at the commit on GitHub.
$later"
    sleep "$seconds_between_looks"
  done
  scripts/verify/verify.sh "$to" site "$end" || fail "$version is on offer, but the site isn't right, or too slow to check in time. $later"
  [ -n "$has_phones" ] || fail "computers have $version and the site is right, but Beta has no iPhone app of it yet. Run this again"
  exit 0
fi

if [ "$step" = says ] || [ "$step" = notice ]; then
  latest=$(gh release view --json tagName --jq .tagName)
  offered=$(sed -n "s/^version latest$/version ${latest#v}/; s/^version //p" scripts/notice.txt)
  gh release download "v$offered" --pattern release.txt --dir "$work" || fail "couldn't get what's published of $offered"
  MEH_BUILD=$(sed -n 's/^build //p' "$work/release.txt")
  [ "$offered" != 0.1.0 ] || MEH_BUILD=1441
  export MEH_BUILD
  may_be_offered "$offered"
  text=$(scripts/release.sh --notice-says scripts/notice.txt "${latest#v}")
  if [ "$step" = says ]; then
    printf '%s\n' "$text"
    exit 0
  fi
  [ "${MEH_APPROVED-$text}" = "$text" ] || fail "this would sign something else than what was approved:
$text"
  unlock "${2:-}"
  scripts/release.sh --notice "$work/key.pem" "$work/notice" scripts/notice.txt "${latest#v}"
  rm "$work/key.pem"
  put_on_the_site "$work/notice"
  exit 0
fi

version=$(scripts/version.sh)
case "$version" in *.changed) fail "commit first. A release is built from a commit" ;; esac
MEH_VERSION=$version
MEH_BUILD=$(scripts/version.sh --build)
export MEH_VERSION MEH_BUILD
build="$version $(git rev-parse HEAD)"
is_release() { case "$version" in *-dev.*) return 1 ;; esac; }
notes=release-notes/$version.md
! is_release || [ -s "$notes" ] || fail "$notes has to say what's new for the people who use meh. Commit it, and tag that commit"

if [ "$step" != draft ]; then
  . scripts/built-in.sh
  scripts/release.sh --check "$MEH_RELEASE_KEYS"
  scripts/release.sh --built-in "$MEH_SENTRY_DSN" "$MEH_GITHUB_APP" "$MEH_SENTRY_APP"
  ! is_release || for name in MEH_SENTRY_DSN MEH_GITHUB_APP MEH_SENTRY_APP; do
    theirs=$(gh variable get "$name") || fail "GitHub didn't say what $name is, and every part of a release needs the same"
    eval "[ \"\$$name\" = \"\$theirs\" ]" || fail "$name is something else here than on GitHub. Take it out of the terminal and of git config, and it comes from there"
  done
fi

is_of_this_commit() {
  [ -f "$to/build" ] || fail "$to has no finished build. The Release workflow makes one, or mise release mac"
  [ "$(cat "$to/build")" = "$build" ] || fail "$to is of $(cat "$to/build"), but this is $build"
}
send_symbols() {
  is_release && [ "$MEH_SENTRY_DSN" != none ] || return 0
  SENTRY_ORG=meh-21 SENTRY_PROJECT=meh scripts/upload-symbols.sh "$1" ||
    fail "Sentry didn't get the debug files, but what was built is fine. Sign in with: mise x -- sentry auth login. Then run:
SENTRY_ORG=meh-21 SENTRY_PROJECT=meh mise x -- scripts/upload-symbols.sh $1"
}

case "$step" in
  mac)
    [ "$(uname -s)-$(uname -m)" = Darwin-arm64 ] || fail "this needs a Mac with Apple silicon"
    mkdir -p "$to"
    [ -z "$(ls -A "$to")" ] || fail "$to isn't empty"
    . scripts/mac-identity.sh
    mac_identity_load "$work"
    scripts/mac-check.sh
    rm -rf target/symbols
    for kind in linux-x64 linux-arm64 darwin-x64 darwin-arm64; do scripts/mehd.sh --release "$to" "$kind"; done
    for chip in arm64 x64; do scripts/package.sh "$to/mehd-darwin-$chip" "$to"; done
    echo "$build" > "$to/build"
    send_symbols target/symbols
    echo "$to is ready for mise release apps, on a computer with Docker"
    ;;
  apps)
    is_of_this_commit
    chmod 755 "$to"/mehd-*
    git clone --quiet "file://$PWD" "$work/meh"
    chip=$(uname -m | sed 's/x86_64/x64/; s/aarch64/arm64/')
    [ ! -e "$to/meh-linux-$chip.tar.gz" ] || fail "$to has the Linux app for $chip already, and it may be inspected by now. To build it again, start over in an empty folder"
    rm -rf target/in-ubuntu/*/symbols
    scripts/in-ubuntu.sh 22.04 "$work/meh" "$to" scripts/package.sh "/out/mehd-linux-$chip" /out
    [ "$chip" != x64 ] || scripts/in-ubuntu.sh 24.04 "$work/meh" "$to" scripts/package.sh --windows /out/mehd-linux-x64 /out
    send_symbols target/in-ubuntu/22.04/symbols
    [ "$chip" != x64 ] || send_symbols target/in-ubuntu/24.04/symbols
    ;;
  draft)
    is_release || fail "this is $version, and a release is the commit with the tag v${version%%-*}"
    is_of_this_commit
    [ "$(tag_on_github "$version")" = "$(git rev-parse HEAD)" ] || fail "push the tag first: git push origin v$version"
    for file in mehd-linux-x64 mehd-linux-arm64 mehd-darwin-x64 mehd-darwin-arm64 \
      meh-mac-arm64.dmg meh-mac-x64.dmg meh-windows-x64.exe meh-linux-x64.tar.gz meh-linux-arm64.tar.gz; do
      [ -f "$to/$file" ] || fail "there's no $to/$file, and people would miss it. mise release apps makes the Linux app of the computer it runs on, also on a Mac"
    done
    grep -qx 'version latest' scripts/notice.txt || fail "scripts/notice.txt holds everybody at another version, so the notice wouldn't offer this one"
    ! gh release view "v$version" > /dev/null 2>&1 || fail "GitHub already has a release or a draft of $version"
    unlock "${3:-}"
    scripts/release.sh "$work/key.pem" "$work" "$to"/mehd-* "$to"/meh-*
    rm "$work/key.pem"
    cp "$work/notice" "$work/install" "$work/$version"/release.txt* "$to/"
    gh release create "v$version" --verify-tag --draft --title "meh $version" --notes-file "$notes" "$work/install" "$work/$version"/*
    ;;
esac
