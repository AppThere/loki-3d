#!/bin/sh
# Every check for the engine workspace, as CI runs them. The Compose front end has its own: loki-3d/scripts/check.sh.
set -eu
cd "$(dirname "$0")/.."
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
# Every dependency's licence is one the suite allows (standards/licences.md), and it comes from crates.io.
cargo deny check licenses sources
