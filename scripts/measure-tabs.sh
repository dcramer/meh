#!/bin/sh

set -eu
cd "$(dirname "$0")/.."

traced=$(mktemp)
trap 'rm -f "$traced"' EXIT
tests=${1:-}
if [ -z "$tests" ]; then
  cargo test --locked --workspace --exclude meh-app --exclude meh-app-web --release --test all --no-run
  tests=$(cargo test --locked --workspace --exclude meh-app --exclude meh-app-web --release --test all --no-run --message-format json 2> /dev/null |
    node -e 'require("readline").createInterface({ input: process.stdin }).on("line", (line) => { const it = JSON.parse(line); if (it.executable && it.target.name === "all" && it.package_id.includes("mehd")) console.log(it.executable); })')
fi
cd crates/mehd
said=$(GIT_TRACE2=$traced "$tests" --ignored --exact gateway::tabs::how_long_a_threads_tabs_take_while_it_works --nocapture 2>&1) ||
  { echo "$said" >&2; exit 1; }
echo "$said" | grep '^median'
