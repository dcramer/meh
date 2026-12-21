#!/bin/sh

set -eux
cd "$(dirname "$0")/.."

scripts/packages.sh web/conversation
npm --prefix web/conversation test
web/conversation/node_modules/.bin/ast-grep scan --no-ignore hidden
node --test scripts/licenses/licenses.test.mjs scripts/install.test.mjs
node scripts/licenses/licenses.mjs --check
node scripts/node.mjs --check
CARGO_PROFILE_DEV_DEBUG=none cargo nextest run --locked --workspace --exclude meh-app
