#!/usr/bin/env bash
# Build `FoldclipFFI.xcframework` (macOS arm64 static library) and matching Swift UniFFI bindings.
#
# Usage:
#   scripts/build-macos-xcframework.sh [--out-dir <dir>] [--install]
#
# Options:
#   --out-dir <dir>  Output directory for FoldclipFFI.xcframework and foldclip_ffi.swift
#                    (default: build/macos-ffi at repository root)
#   --install        Also copy the generated XCFramework and Swift bindings into
#                    apps/macos/Vendor/ and apps/macos/Sources/FoldclipCoreBridge/Generated/
#   -h, --help       Show this help message
#
# Honours CARGO_TARGET_DIR when set; otherwise compiles in a temporary target directory that is
# deleted on exit so `core/target/` is never left behind locally.
set -euo pipefail

usage() {
  awk 'NR==1{next} /^#/{sub(/^# ?/, ""); print; next} {exit}' "$0"
}

repo_root=$(cd "$(dirname "$0")/.." && pwd)
out_dir="$repo_root/build/macos-ffi"
install_into_app=0

while [ "$#" -gt 0 ]; do
  case "$1" in
    --out-dir)
      if [ "$#" -lt 2 ]; then
        echo "error: --out-dir requires a value" >&2
        exit 2
      fi
      out_dir="$2"
      shift 2
      ;;
    --install)
      install_into_app=1
      shift
      ;;
    -h | --help)
      usage
      exit 0
      ;;
    *)
      echo "error: unknown argument: $1" >&2
      usage >&2
      exit 2
      ;;
  esac
done

if [ "$(uname -s)" != "Darwin" ]; then
  echo "error: FoldclipFFI.xcframework can only be built on macOS (xcodebuild required)" >&2
  exit 1
fi

if ! command -v xcodebuild >/dev/null 2>&1; then
  echo "error: xcodebuild not found; Xcode is required to create an XCFramework" >&2
  exit 1
fi

mkdir -p "$out_dir"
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

tmp_bindings=$(mktemp -d)
tmp_headers=$(mktemp -d)

cleanup() {
  rm -rf "$tmp_bindings" "$tmp_headers"
  if [ "$keep_target" -eq 0 ]; then
    rm -rf "$target_dir"
  fi
}
trap cleanup EXIT

rust_target="aarch64-apple-darwin"
if command -v rustup >/dev/null 2>&1; then
  if ! grep -qx "$rust_target" < <(rustup target list --installed); then
    rustup target add "$rust_target"
  fi
fi

cd "$repo_root/core"

# Match `Package.swift` (.macOS(.v14)) and `Info.plist` (LSMinimumSystemVersion = 14.0) so
# Rust and bundled C crates (e.g. sqlite3, blake3) do not inherit the host macOS SDK version.
export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-14.0}"

# Build the arm64 staticlib + dylib for FoldclipFFI, plus the host `uniffi-bindgen` binary.
CARGO_TARGET_DIR="$target_dir" cargo build --locked --release --target "$rust_target" \
  -p foldclip-ffi --lib
CARGO_TARGET_DIR="$target_dir" cargo build --locked --release \
  -p foldclip-ffi --features cli --bin uniffi-bindgen

dylib_path="$target_dir/$rust_target/release/libfoldclip_ffi.dylib"
staticlib_path="$target_dir/$rust_target/release/libfoldclip_ffi.a"
bindgen_bin="$target_dir/release/uniffi-bindgen"

for required in "$dylib_path" "$staticlib_path" "$bindgen_bin"; do
  if [ ! -f "$required" ]; then
    echo "error: expected build artifact missing: $required" >&2
    exit 1
  fi
done

"$bindgen_bin" generate "$dylib_path" --language swift --out-dir "$tmp_bindings"

swift_file="$tmp_bindings/foldclip_ffi.swift"
header_file="$tmp_bindings/foldclip_ffiFFI.h"
modulemap_file=""
for candidate in "$tmp_bindings/foldclip_ffiFFI.modulemap" "$tmp_bindings/foldclip_ffi.modulemap"; do
  if [ -f "$candidate" ]; then
    modulemap_file="$candidate"
    break
  fi
done

if [ ! -f "$swift_file" ] || [ ! -f "$header_file" ] || [ -z "$modulemap_file" ]; then
  echo "error: expected UniFFI Swift outputs missing in $tmp_bindings" >&2
  ls -la "$tmp_bindings" >&2
  exit 1
fi

cp "$header_file" "$tmp_headers/foldclip_ffiFFI.h"
cp "$modulemap_file" "$tmp_headers/module.modulemap"

xcframework_out="$out_dir/FoldclipFFI.xcframework"
rm -rf "$xcframework_out"
xcodebuild -create-xcframework \
  -library "$staticlib_path" \
  -headers "$tmp_headers" \
  -output "$xcframework_out"

cp "$swift_file" "$out_dir/foldclip_ffi.swift"

if [ "$install_into_app" -eq 1 ]; then
  vendor_dir="$repo_root/apps/macos/Vendor"
  generated_dir="$repo_root/apps/macos/Sources/FoldclipCoreBridge/Generated"
  mkdir -p "$vendor_dir" "$generated_dir"
  rm -rf "$vendor_dir/FoldclipFFI.xcframework"
  cp -R "$xcframework_out" "$vendor_dir/FoldclipFFI.xcframework"
  cp "$out_dir/foldclip_ffi.swift" "$generated_dir/foldclip_ffi.swift"
  echo "installed FoldclipFFI.xcframework and foldclip_ffi.swift into apps/macos/"
fi

echo "built macOS arm64 XCFramework and Swift bindings in $out_dir"
