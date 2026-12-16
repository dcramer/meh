#!/usr/bin/env bash

set -uo pipefail
kind=$1
shift
folder=$(cd "$(dirname "$0")/.." && pwd)/target/failed
mkdir -p "$folder"
log=$folder/$kind-$(date +%Y%m%d-%H%M%S)-$$.log

"$@" 2>&1 | tee "$log"
status=$?
if [ "$status" = 0 ]; then
  rm "$log"
else
  echo "failed. Everything it printed is in $log" >&2
fi
exit "$status"
