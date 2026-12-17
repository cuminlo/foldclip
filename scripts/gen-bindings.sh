#!/usr/bin/env bash
# Generate Swift or Kotlin bindings for `foldclip-ffi` from the compiled cdylib.
# Usage: scripts/gen-bindings.sh <swift|kotlin> [out-dir]
#
# Builds the `foldclip-ffi` cdylib with the exact `uniffi` version pinned in core/Cargo.lock and
# runs the workspace-local `uniffi-bindgen` binary against it, so the generated sources always
# match the Rust scaffolding. Honours an existing CARGO_TARGET_DIR; otherwise builds into a
# temporary directory that is removed on exit.
#
# Output (default: build/bindings/<language>/ at the repository root); the module name is the
# library stem `foldclip_ffi`:
#   swift   → foldclip_ffi.swift, foldclip_ffiFFI.h, foldclip_ffi.modulemap
#   kotlin  → uniffi/foldclip_ffi/foldclip_ffi.kt
set -euo pipefail

if [ "$#" -lt 1 ] || [ "$#" -gt 2 ]; then
  echo "usage: $0 <swift|kotlin> [out-dir]" >&2
  exit 2
fi

language="$1"
case "$language" in
  swift | kotlin) ;;
  *)
    echo "unsupported language '$language' (expected swift or kotlin)" >&2
    exit 2
    ;;
esac

repo_root=$(cd "$(dirname "$0")/.." && pwd)
out_dir="${2:-$repo_root/build/bindings/$language}"
mkdir -p "$out_dir"
# Resolve to absolute paths before `cd core` below; relative arguments would otherwise point
# inside the workspace.
out_dir=$(cd "$out_dir" && pwd)

if [ -n "${CARGO_TARGET_DIR:-}" ]; then
  target_dir="$CARGO_TARGET_DIR"
  mkdir -p "$target_dir"
  target_dir=$(cd "$target_dir" && pwd)
  keep_target=1
else
  target_dir=$(mktemp -d)
  keep_target=0
fi
cleanup() {
  if [ "$keep_target" -eq 0 ]; then
    rm -rf "$target_dir"
  fi
}
trap cleanup EXIT

case "$(uname -s)" in
  Darwin) library="$target_dir/release/libfoldclip_ffi.dylib" ;;
  *) library="$target_dir/release/libfoldclip_ffi.so" ;;
esac

# One build of the cdylib plus the bindgen binary (with the `cli` feature that enables UniFFI's
# cli feature); bindgen runs inside the workspace so it can read the library's metadata.
# The core release profile strips symbols, which also removes UniFFI's metadata symbols on ELF;
# keep symbols for this intermediate binding-generation build only.
cd "$repo_root/core"
CARGO_TARGET_DIR="$target_dir" CARGO_PROFILE_RELEASE_STRIP=none \
  cargo build --locked --release -p foldclip-ffi --features cli \
  --lib --bin uniffi-bindgen
"$target_dir/release/uniffi-bindgen" generate "$library" --language "$language" \
  --out-dir "$out_dir"

echo "generated $language bindings in $out_dir"
