#!/bin/sh
set -eu

"${CARGO_TARGET_DIR:-target}/debug/mehd" --version > /dev/null
