#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../../.."
d=$(mktemp -d)
f=number,title,author,labels,createdAt,updatedAt,closedAt,stateReason,body,comments
jobs=()
git fetch --quiet origin main & jobs+=($!)
gh issue list --state open --limit 1000 --json $f > "$d/open.json" & jobs+=($!)
gh issue list --state closed --limit 1000 --json $f > "$d/closed.json" & jobs+=($!)
gh pr list --state open --limit 1000 --json number,title,author,isDraft,createdAt,updatedAt,body,files,comments,reviews,closingIssuesReferences,headRefOid > "$d/pulls.json" & jobs+=($!)
gh api --paginate 'repos/{owner}/{repo}/collaborators' --jq '.[] | select(.permissions.push) | .login' > "$d/ours" & jobs+=($!)
for job in "${jobs[@]}"; do wait "$job"; done

oldest=$(jq -r 'map(.createdAt) | min // empty' "$d/open.json")
TZ=UTC git log --date=iso-local --format='%h %cd %s' ${oldest:+--since="$oldest"} origin/main > "$d/commits"
outside='($ours | split("\n")) as $ours | .[] | select(.author.login as $by | $ours | index($by) | not)
  | "#\(.number) \(.author.login), \(.comments + (.reviews // []) | map(select(.author.login as $by | $ours | index($by))) | length) answers: \(.title)"'
echo "in $d: $(jq length "$d/open.json") open issues, $(wc -l < "$d/commits") commits since the oldest"
echo "issues from users:"
jq -r --rawfile ours "$d/ours" "$outside" "$d/open.json"
echo "pull requests from others:"
jq -r --rawfile ours "$d/ours" "$outside" "$d/pulls.json"
