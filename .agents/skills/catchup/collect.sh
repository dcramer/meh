#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../../.."
mark=$(git rev-parse --path-format=absolute --git-common-dir)/catchup
if [ "${1:-}" = --done ]; then
  cp "$2/mark" "$mark"
  exit
fi

since=${1:-}
from=
d=$(mktemp -d)
git fetch --quiet origin main
to=$(git rev-parse origin/main)
echo "$(jq -nr 'now | todate') $to" > "$d/mark"
if [ -z "$since" ] && [ -s "$mark" ]; then read -r since from < "$mark"; fi
[ -n "$since" ] || since=$(jq -nr 'now - 86400 | todate')
[ -n "$from" ] || from=$(git rev-list -1 --before="$since" origin/main)
[ -n "$from" ] || from=$(git rev-list --max-parents=0 origin/main | tail -1)
git log --reverse --format='%h %an: %s' "$from..$to" > "$d/commits"
git diff --stat=120 "$from" "$to" -- AGENTS.md CONTRIBUTING.md DESIGN.md .agents/skills > "$d/rules"

get() {
  local file=$1
  shift
  "$@" > "$d/$file" || echo "FAILED: $file"
}
f=number,title,author,createdAt
get pulls.json gh pr list --state open --limit 1000 --json $f,isDraft,updatedAt,reviewDecision,body &
get new.json gh issue list --state all --limit 1000 --search "created:>=$since" --json $f,state,labels,body &
get closed.json gh issue list --state closed --limit 1000 --search "closed:>=$since" --json $f,closedAt,stateReason &
get open.json gh issue list --state open --limit 1000 --json $f,comments &
get comments gh api --paginate "repos/{owner}/{repo}/issues/comments?since=$since&per_page=100" --jq '.[] | select(.user.type != "Bot")
  | "#\(.issue_url | split("/") | last) \(.user.login) \(.created_at): \(.body | gsub("\\s+"; " ") | .[:400])"' &
get runs.json gh run list --limit 100 --created ">=$since" --json workflowName,status,conclusion,createdAt,url &
get releases.json gh release list --limit 5 --json tagName,publishedAt,isDraft,isPrerelease &
get me gh api user --jq .login &
get ours gh api --paginate 'repos/{owner}/{repo}/collaborators' --jq '.[] | select(.permissions.push) | .login' &
wait
git config user.name >> "$d/me" || true
[ -s "$d/ours" ] && jq -r --rawfile ours "$d/ours" '($ours | split("\n")) as $ours | .[] | select(.author.login as $by | $ours | index($by) | not)
  | "#\(.number) \(.author.login), last word from \((.comments | last | .author.login) // "nobody else"): \(.title)"' "$d/open.json" > "$d/outside" || echo "FAILED: outside"
echo "since $since, $from..$to, in $d"
wc -l "$d"/{commits,comments,rules}
