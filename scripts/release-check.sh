#!/bin/sh

set -eux
cd "$(dirname "$0")/.."

if grep -q 'CLIENT_SECRET: &str = ""' crates/mehd/src/gateway/github.rs; then
  echo "meh's GitHub app has no client secret in crates/mehd/src/gateway/github.rs, so nobody could sign in" >&2
  exit 1
fi

scripts/packages.sh web/conversation
npm --prefix web/conversation test
web/conversation/node_modules/.bin/ast-grep scan --no-ignore hidden
node --test scripts/licenses/licenses.test.mjs scripts/install.test.mjs
node scripts/licenses/licenses.mjs --check
cargo test --locked --workspace --exclude meh-app
