#!/usr/bin/env bash
# Build `AppIcon.icns` for Foldclip.app from the SVG master.
#
# Usage:
#   scripts/build-macos-app-icon.sh [--output <path>]
#
# Options:
#   --output <path>  Output .icns path (default: apps/macos/Resources/AppIcon.icns)
#   -h, --help       Show this help message
set -euo pipefail

usage() {
  awk 'NR==1{next} /^#/{sub(/^# ?/, ""); print; next} {exit}' "$0"
}

repo_root=$(cd "$(dirname "$0")/.." && pwd)
source_svg="$repo_root/assets/icon/FoldclipIcon.svg"
output_icns="$repo_root/apps/macos/Resources/AppIcon.icns"

while [ "$#" -gt 0 ]; do
  case "$1" in
    --output)
      if [ "$#" -lt 2 ]; then
        echo "error: --output requires a value" >&2
        exit 2
      fi
      output_icns="$2"
      shift 2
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

case "$output_icns" in
  *.icns) ;;
  *)
    echo "error: --output path must end with .icns (got: $output_icns)" >&2
    exit 2
    ;;
esac

if [ "$(uname -s)" != "Darwin" ]; then
  echo "error: Foldclip app icon can only be built on macOS (requires sips and iconutil)" >&2
  exit 1
fi

if [ ! -f "$source_svg" ]; then
  echo "error: icon master not found at: $source_svg" >&2
  exit 1
fi

work_dir=$(mktemp -d "${TMPDIR:-/tmp}/foldclip-icon.XXXXXX")
trap 'rm -rf "$work_dir"' EXIT

iconset="$work_dir/AppIcon.iconset"
mkdir -p "$iconset"

master_png="$work_dir/master-1024.png"
sips -s format png "$source_svg" --out "$master_png" >/dev/null

render() {
  local size="$1" name="$2"
  sips -z "$size" "$size" "$master_png" --out "$iconset/$name" >/dev/null
}

render 16 icon_16x16.png
render 32 icon_16x16@2x.png
render 32 icon_32x32.png
render 64 icon_32x32@2x.png
render 128 icon_128x128.png
render 256 icon_128x128@2x.png
render 256 icon_256x256.png
render 512 icon_256x256@2x.png
render 512 icon_512x512.png
render 1024 icon_512x512@2x.png

output_parent=$(dirname "$output_icns")
mkdir -p "$output_parent"
iconutil -c icns "$iconset" -o "$output_icns"

echo "Built $output_icns from $source_svg"
