#!/bin/sh

set -eu
cd "$(dirname "$0")/.."

fail() { echo "$*" >&2; exit 1; }

[ $# = 1 ] || fail "say which run of the Nightly workflow"
run=$1
most_attempts=3
most_tests=20
title="Nightlies don't get through"

result=$(gh run view "$run" --json status,conclusion,attempt,url --jq '"\(.status) \(.conclusion) \(.attempt) \(.url)"')
read -r status conclusion attempt url <<END
$result
END
[ "$status" = completed ] || { echo "$url is running again already"; exit 0; }
issue=$(gh issue list --state open --label dev --limit 1000 --json number,title,author \
  --jq "[.[] | select(.title == \"$title\" and (.author.login | endswith(\"github-actions\")))][0].number // \"\"")
jobs=$(gh run view "$run" --json jobs --jq '.jobs[] | "\(.conclusion) \(.name)"')

if [ "$conclusion" = success ]; then
  got_everywhere=$(printf '%s\n' "$jobs" | grep '^success testflight' || true)
  if [ -n "$issue" ] && [ -n "$got_everywhere" ]; then gh issue close "$issue" --comment "It works again: $url"; fi
  exit 0
fi

newer=$(gh run list --workflow nightly.yml --branch main --status success --limit 1 --json databaseId --jq '.[0].databaseId // 0')
[ "$newer" -lt "$run" ] || { echo "a newer nightly has worked since, so nothing is missing"; exit 0; }

failed_tests() {
  escape=$(printf '\033')
  { gh run view "$run" --attempt "$1" --log-failed || true; } | sed "s/$escape\\[[0-9;]*m//g; s/\\^\\[\\[[0-9;]*m//g" | awk -F '\t' '
    $1 != job { job = $1; has_ended = 0 }
    { said = $0; sub(/^[^\t]*\t[^\t]*\t[^ ]* /, "", said) }
    said ~ /^ +Summary \[/ { has_ended = 1 }
    has_ended && substr(said, 1, 12) ~ /^ *[A-Z][A-Z0-9 +-]*$/ && substr(said, 13) ~ /^ \[ *[0-9.]+s\] \( *[0-9]+\/[0-9]+\) / {
      sub(/^[^)]*\) /, "", said)
      print job "\t" said
    }
    !has_ended && said ~ /^ *✖ .* \([0-9.]+ms\)$/ {
      sub(/^ *✖ /, "", said)
      sub(/ \([0-9.]+ms\)$/, "", said)
      print job "\t" said
    }
  ' | sort -u
}

tests=$(failed_tests "$attempt")
same=
[ -z "$tests" ] || [ "$attempt" = 1 ] || [ "$tests" != "$(failed_tests $((attempt - 1)))" ] || same=yes

if [ -z "$same" ] && [ "$attempt" -lt "$most_attempts" ]; then
  echo "it ended with $conclusion, so what's missing runs again, for time $((attempt + 1)) of $most_attempts"
  ! gh run rerun "$run" --failed || exit 0
  ! gh run rerun "$run" || exit 0
fi

in_the_way() {
  printf '%s\n' "$jobs" | grep -vE '^(success |skipped |$)' | while read -r conclusion name; do
    printf '%s\n' "- $name: $conclusion"
    printf '%s\n' "$tests" | JOB=$name awk -F '\t' -v most="$most_tests" '
      $1 == ENVIRON["JOB"] { gsub(/`/, "", $2); if (++count <= most) print "  - `" $2 "`" }
      END { if (count > most) print "  - and " count - most " more" }
    '
  done
}

says="The nightly of $(date -u +%F) didn't get through, and doesn't try again by itself${same:+, because the same tests failed twice in a row}: $url

$(in_the_way)

What it got out before that stays. The log says what's wrong. Once that's fixed on \`main\`, the next night makes one, and closes this."
if [ -n "$issue" ]; then
  gh issue comment "$issue" --body "$says"
else
  gh issue create --title "$title" --label dev --body "$says"
fi
