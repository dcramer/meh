#!/bin/sh

set -eux
cd "$(dirname "$0")/.."

scripts/packages.sh web/conversation
npm --prefix web/conversation test
web/conversation/node_modules/.bin/ast-grep scan --no-ignore hidden
node --test scripts/licenses/licenses.test.mjs scripts/install.test.mjs
node scripts/licenses/licenses.mjs --check
cargo test --locked --workspace --exclude meh-app
