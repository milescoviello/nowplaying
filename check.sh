#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"
cargo fmt --all --check
cargo clippy --locked --quiet --all-targets
cargo test --locked --quiet
if grep -rnE '192\.168\.|10\.[0-9]+\.[0-9]+\.[0-9]+|/home/[a-z]' src overlay plasmoid; then
    echo "check: private address or home path in the code" >&2; exit 1
fi
echo "check: ok"
