#!/bin/sh

set -eu
[ -n "${MEH_WAS_PATH:-}" ] || exec "$@"
for name in $MEH_WAS; do
  eval "was=\${MEH_WAS_$name:-} is=\${$name:-}"
  case "$name=$was" in "RUSTUP_TOOLCHAIN=$is" | JAVA_HOME=*/mise/installs/*) was='' ;; esac
  if [ -n "$was" ]; then export "$name=$was"; else unset "$name"; fi
  unset "MEH_WAS_$name"
done
PATH=$MEH_WAS_PATH
unset MEH_TOOLS MEH_WAS MEH_WAS_PATH __MISE_DIFF __MISE_ORIG_PATH __MISE_SESSION
exec "$@"
