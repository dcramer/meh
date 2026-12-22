#!/bin/sh

set -eu
cd "$(dirname "$0")/.."

fail() { echo "$*" >&2; exit 1; }

[ $# -ge 4 ] || fail 'say which Ubuntu, which checkout to build, which folder is /out, and what to run'
ubuntu=$1
checkout=$(cd "$2" && pwd)
out=$(cd "$3" && pwd)
shift 3
docker info > /dev/null 2>&1 || fail "this needs Docker, running and open to $(id -un)"

image=meh-release:$ubuntu
tar -c -C scripts/release-image Dockerfile -C "$PWD" .node-version agents/node.sums rust-toolchain.toml scripts/bootstrap.sh |
  docker build --quiet --build-arg "UBUNTU=$ubuntu" --tag "$image" - > /dev/null
kept=$PWD/target/in-ubuntu
mkdir -p "$kept/$ubuntu" "$kept/registry"
docker run --rm --user "$(id -u):$(id -g)" --workdir /meh \
  --volume "$checkout:/meh" --volume "$out:/out" \
  --volume "$kept/$ubuntu:/target" --volume "$kept/registry:/opt/cargo/registry" \
  --env CARGO_TARGET_DIR=/target --env MEH_VERSION --env MEH_BUILD --env MEH_RELEASE_KEYS --env MEH_NIGHTLY_KEYS --env MEH_BUILT_FOR \
  --env MEH_SENTRY_DSN --env MEH_GITHUB_APP --env MEH_SENTRY_APP \
  "$image" "$@"
