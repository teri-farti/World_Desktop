#!/usr/bin/env sh
set -eu
cd "$(dirname "$0")/.."
cargo build --workspace --locked --release --features "${1:-linux}"
