#!/bin/sh

set -eu
cd "$(dirname "$0")/.."

fail() { echo "$*" >&2; exit 1; }
usage() {
  fail "scripts/nightly.sh look                      is there anything new since the nightly on offer?
scripts/nightly.sh tag                       name the commit on GitHub, while its workflows are still what main has
scripts/nightly.sh notes <since> <notes> [answer]  write what's new since that version to a file, and for phones to
                                             GITHUB_OUTPUT, from a model's answer or else from titles
scripts/nightly.sh sign <built> <signed>      sign what GitHub built, with the key in MEH_NIGHTLY_KEY
scripts/nightly.sh inspect <signed>           read every file in it, as for a release
scripts/nightly.sh publish <signed> [notes]   put it on GitHub with the notes in that file, and only then offer it"
}

case "${1:-}-$#" in look-1 | tag-1 | notes-3 | notes-4 | sign-3 | inspect-2 | publish-2 | publish-3) ;; *) usage ;; esac
kept=14
. scripts/keys.sh
version=${MEH_VERSION:-$(scripts/version.sh)}
build=$(scripts/version.sh --build)
commit=$(git rev-parse HEAD)
name=${version%%+*}
tag=v$name
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
trap 'exit 1' HUP INT TERM

feed=nightly-notice
notice_at() { gh api "repos/{owner}/{repo}/contents/notice?ref=$feed" > "$work/there.json" 2> "$work/why"; }
offered() {
  if notice_at; then
    node -p 'Buffer.from(JSON.parse(fs.readFileSync(0, "utf8")).content, "base64").toString()' < "$work/there.json" > "$work/notice"
    sed -n 's/^build \([0-9][0-9]*\)$/\1/p' "$work/notice" | grep . || fail "the notice of the nightly on offer doesn't say its build"
    return
  fi
  grep -q 'Not Found (HTTP 404)' "$work/why" || fail "GitHub didn't say which nightly is on offer: $(cat "$work/why")"
  echo 0
}
is_nightly() { case "$version" in *.changed) return 1 ;; *-dev.*) ;; *) return 1 ;; esac; }
tags() { gh api --paginate "repos/{owner}/{repo}/git/matching-refs/tags/v" --jq '.[] | "\(.object.sha) \(.ref)"' || fail "GitHub didn't say which tags it has"; }
is_of_this_commit() { [ "$(cat "$1/build")" = "$version $commit" ] || fail "$1 is of $(cat "$1/build"), but this is $version $commit"; }

case "$1" in
  look)
    last=$(offered)
    is_new=false
    if ! is_nightly; then
      echo "$version is a release, so there's no nightly of it" >&2
    elif [ "$build" -le "$last" ]; then
      echo "build $last is on offer, and main has nothing newer" >&2
    else
      is_new=true
    fi
    since=''
    [ "$last" = 0 ] || since=$(sed -n 's/^version \([0-9.]*-dev\.[0-9]*\)+.*$/v\1/p' "$work/notice")
    gh api 'repos/{owner}/{repo}/contents/notice?ref=release-notice' -H 'Accept: application/vnd.github.raw+json' > "$work/stable"
    release=v$(sed -n 's/^version //p' "$work/stable")
    is_before() { git merge-base --is-ancestor "refs/tags/$1" "$2" 2> /dev/null; }
    if is_before "$release" HEAD && { ! is_before "$since" HEAD || is_before "$since" "refs/tags/$release"; }; then since=$release; fi
    printf 'is_new=%s\ncommit=%s\nsince=%s\nversion=%s\n' "$is_new" "$commit" "$since" "$version"
    ;;
  tag)
    is_nightly || fail "$version isn't a nightly"
    tags > "$work/tags"
    there=$(sed -n "s|^\([0-9a-f]*\) refs/tags/$tag\$|\1|p" "$work/tags")
    [ "$there" != "$commit" ] || exit 0
    [ -z "$there" ] || fail "$tag is another commit already: $there"
    gh api --method POST "repos/{owner}/{repo}/git/refs" --silent -f ref="refs/tags/$tag" -f sha="$commit"
    ;;
  notes) node scripts/nightly-notes.mjs "$2" "$tag" "$3" "${4:-}" ;;
  sign)
    is_of_this_commit "$2"
    [ -n "${MEH_NIGHTLY_KEY:-}" ] || fail "MEH_NIGHTLY_KEY isn't set"
    (umask 077 && printf '%s\n' "$MEH_NIGHTLY_KEY" > "$work/key.pem")
    scripts/release.sh --nightly "$work/key.pem" "$3" "$2"/mehd-* "$2"/meh-*
    rm "$work/key.pem"
    cp "$2/build" "$3/build"
    ;;
  inspect)
    is_of_this_commit "$2"
    docker build --quiet --target inspect --tag meh-verify scripts/verify > /dev/null
    node scripts/verify/verify.mjs "$2" --channel nightly --version "$version" --commit "$commit" --installer scripts/install.sh \
      --keys "$MEH_RELEASE_KEYS" --nightly-keys "$MEH_NIGHTLY_KEYS" --report "$2.verified" --only inspect
    ;;
  publish)
    is_of_this_commit "$2"
    is_nightly || fail "$version isn't a nightly"
    last=$(offered)
    [ "$build" -ge "$last" ] || fail "build $last is on offer already, and nobody goes back to $build"
    tags > "$work/tags"
    grep -qxF "$commit refs/tags/$tag" "$work/tags" || fail "$tag isn't this commit on GitHub"
    releases=$(gh release list --limit 1000 --json tagName,isDraft --jq '.[] | "\(.tagName) \(.isDraft)"') || fail "GitHub didn't say what's published"
    is() { printf '%s\n' "$releases" | grep -qxF "$tag $1"; }
    if is false; then
      echo "$tag is published already, so only the offer is missing"
    else
      ! is true || gh release delete "$tag" --yes
      notes="A nightly. It's newer than a release, and it may break."
      [ ! -s "${3:-}" ] || notes=$(cat "$3")
      gh release create "$tag" --verify-tag --draft --prerelease --title "meh $name" \
        --notes "$notes" \
        "$2"/mehd-* "$2"/meh-* "$2/release.txt" "$2/release.txt.sig"
      gh release view "$tag" --json assets --jq '.assets[] | "\(.digest) \(.name)"' | sort > "$work/there"
      (cd "$2" && sha256sum mehd-* meh-* release.txt release.txt.sig | sed 's/^\([0-9a-f]*\) [ *]/sha256:\1 /') | sort > "$work/here"
      cmp "$work/here" "$work/there" || fail "GitHub has other files than what was signed, so this isn't published"
      gh release edit "$tag" --draft=false --prerelease --latest=false
    fi

    if [ "$build" -gt "$last" ]; then
      before=''
      [ "$last" = 0 ] || before=$(node -p 'JSON.parse(fs.readFileSync(0, "utf8")).sha' < "$work/there.json")
      gh api --method PUT "repos/{owner}/{repo}/contents/notice" --silent -f branch="$feed" -f message="Offer $version" \
        -f content="$(openssl base64 -A -in "$2/notice")" ${before:+-f sha="$before"}
    fi
    echo "$version is on offer"

    { printf '%s\n' "$releases" | sed -n 's/ false$//p'; echo "$tag"; } | sort -u |
      sed -n 's/^\(v[0-9.]*-dev\.\([0-9]*\)\)$/\2 \1/p' | sort -rn | tail -n +$((kept + 1)) |
      while read -r _ old; do gh release delete "$old" --yes --cleanup-tag; done
    sed -n 's|^[0-9a-f]* refs/tags/\(v[0-9.]*-dev\.\([0-9]*\)\)$|\2 \1|p' "$work/tags" |
      while read -r number old; do
        [ "$number" -lt "$build" ] && ! printf '%s\n' "$releases" | grep -q "^$old " || continue
        gh api --method DELETE "repos/{owner}/{repo}/git/refs/tags/$old" --silent
      done
    ;;
esac
