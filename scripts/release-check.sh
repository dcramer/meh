#!/bin/sh

set -eux
cd "$(dirname "$0")/.."

scripts/packages.sh web/conversation
npm --prefix web/conversation test
web/conversation/node_modules/.bin/ast-grep scan --no-ignore hidden
node --test scripts/licenses/licenses.test.mjs scripts/install.test.mjs
node scripts/licenses/licenses.mjs --check
node scripts/node.mjs --check
skipped=$PWD/target/skipped-tests
mkdir -p target
rm -f "$skipped"
trap 'node scripts/skipped.mjs "$skipped"' EXIT
MEH_VERSION=${MEH_VERSION:-$(scripts/version.sh)}
export MEH_VERSION
CARGO_PROFILE_DEV_DEBUG=none MEH_TESTS_SKIPPED_GO_IN=$skipped cargo nextest run --locked --workspace --exclude meh-app --exclude meh-app-web
