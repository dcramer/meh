#!/bin/sh

set -eu
cd "$(dirname "$0")/.."
[ $# != 0 ] || set -- web/conversation web/site

folders=$(node scripts/packages-to-install.mjs "$@")
[ -n "$folders" ] || exit 0

exec 9< scripts/packages.sh
if ! perl -MFcntl=:flock -e 'exit !flock STDIN, LOCK_EX | LOCK_NB' <&9; then
  echo 'waiting for another ./dev to install npm packages'
  perl -MFcntl=:flock -e 'flock STDIN, LOCK_EX or die "cannot lock: $!\n"' <&9
fi
folders=$(node scripts/packages-to-install.mjs "$@")
for folder in $folders; do
  echo "$folder lacks packages from its lockfile, so this runs npm ci there"
  npm --prefix "$folder" ci --include=dev --no-audit --no-fund < /dev/null || {
    echo "npm ci failed in $folder" >&2
    exit 1
  }
  left=$(node scripts/packages-to-install.mjs "$folder")
  [ -z "$left" ] || { echo "npm ci in $folder left out packages this computer needs. Run this again" >&2; exit 1; }
done
