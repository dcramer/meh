#!/bin/sh
set -eu
cd "$(dirname "$0")/.."

all=${XDG_CACHE_HOME:-$HOME/.cache}/meh-agents-for-tests
mkdir -p "$all"
exec 9>> "$all/lock"
perl -MFcntl=:flock -e 'open my $lock, ">&=", 9 or die $!; flock $lock, LOCK_EX or die "cannot lock: $!\n"'
node scripts/commands-for-tests.mjs "$all"

[ -L agents/node_modules ] || [ -n "$(node scripts/packages-to-install.mjs agents)" ] || exit 0

these=$all/$(git hash-object agents/package-lock.json)
mkdir -p "$these"

if [ -n "$(node scripts/packages-to-install.mjs "$these")" ]; then
  echo 'getting the agents that tests run, once for all worktrees'
  cp agents/package.json agents/package-lock.json "$these"
  npm --prefix "$these" ci --no-audit --no-fund < /dev/null
fi
touch "$these"
find "$all" -mindepth 1 -maxdepth 1 -type d -mtime +7 -exec rm -rf {} +

rm -rf agents/node_modules
ln -s "$these/node_modules" agents/node_modules
