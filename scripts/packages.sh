#!/bin/sh

set -eu
cd "$(dirname "$0")/.."
[ $# != 0 ] || set -- web/conversation web/site

folders=$(node scripts/packages-to-install.mjs "$@")
[ -n "$folders" ] || exit 0

exec 9< web
if command -v flock > /dev/null && ! flock --nonblock 9; then
  echo 'waiting for another ./dev to install npm packages'
  flock 9
fi
folders=$(node scripts/packages-to-install.mjs "$@")
for folder in $folders; do
  echo "$folder lacks packages from its lockfile, so this runs npm ci there"
  npm --prefix "$folder" ci --include=dev --no-audit --no-fund < /dev/null || {
    echo "npm ci failed in $folder" >&2
    exit 1
  }
done
