#!/bin/sh
# Every check for the engine workspace, as CI runs them. The Compose front end has its own: loki-3d/scripts/check.sh.
set -eu
cd "$(dirname "$0")/.."
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
# The bindings to native libraries are packages of their own, outside the workspace (they need `unsafe`).
for native in native/*/Cargo.toml; do
    cargo clippy --manifest-path "$native" --all-targets --locked -- -D warnings
    cargo test --manifest-path "$native" --locked
done
# Every dependency's licence is one the suite allows (standards/licences.md), and it comes from crates.io.
cargo deny check licenses sources
