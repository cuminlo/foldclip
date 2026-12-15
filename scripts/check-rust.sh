#!/usr/bin/env bash
# Run a workspace-wide Rust typecheck in an ephemeral target directory so
# core/target/ is never created or left behind on disk.
set -euo pipefail

repo_root=$(cd "$(dirname "$0")/.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

(cd "$repo_root/core" && CARGO_TARGET_DIR="$tmp" cargo check -q --locked --workspace --all-targets)
