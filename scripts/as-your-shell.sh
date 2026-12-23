#!/bin/sh

set -eu
[ -n "${__MISE_DIFF:-}" ] || exec "$@"
before=$(cd / && mise hook-env -s bash)
if [ -z "${MISE_SHELL:-}" ]; then
  before=$(printf '%s\n' "$before" | sed '/^export PATH=/q')
  unset __MISE_DIFF __MISE_ORIG_PATH __MISE_SESSION
fi
eval "$before" 2> /dev/null
for name in $(env | sed -En 's/^(usage_[a-z_]*|MISE_TASK_[A-Z_]*)=.*/\1/p'); do unset "$name"; done
unset MISE_CONFIG_ROOT MISE_ORIGINAL_CWD MISE_PROJECT_ROOT
exec "$@"
