#!/usr/bin/env bash
# Assemble and code-sign `Foldclip.app` from the `apps/macos` SwiftPM build output.
#
# Usage:
#   scripts/bundle-macos-app.sh [--configuration <debug|release>] [--binary <path>]
#                               [--output <path>] [--version <semver>] [--build-number <num>]
#
# Options:
#   --configuration <cfg>  SwiftPM build configuration when --binary is omitted (default: release)
#   --binary <path>        Path to prebuilt FoldclipApp executable (skips `swift build`)
#   --output <path>        Output .app bundle path (default: apps/macos/dist/Foldclip.app)
#   --version <semver>     CFBundleShortVersionString (default: parsed from core/Cargo.toml)
#   --build-number <num>   CFBundleVersion (default: $GITHUB_RUN_NUMBER or 1)
#   -h, --help             Show this help message
#
# Environment:
#   CODESIGN_IDENTITY     Certificate name or SHA-1 fingerprint in the keychain search list to sign
#                         with (default: unset, ad-hoc `--sign -`). A certificate keeps the
#                         designated requirement stable across builds so TCC grants survive upgrades
#                         (ADR 0009).
set -euo pipefail

usage() {
  awk 'NR==1{next} /^#/{sub(/^# ?/, ""); print; next} {exit}' "$0"
}

repo_root=$(cd "$(dirname "$0")/.." && pwd)
configuration="release"
binary_path=""
output_app="$repo_root/apps/macos/dist/Foldclip.app"
app_version=""
build_number="${GITHUB_RUN_NUMBER:-1}"

while [ "$#" -gt 0 ]; do
  case "$1" in
    --configuration)
      if [ "$#" -lt 2 ]; then
        echo "error: --configuration requires a value" >&2
        exit 2
      fi
      configuration="$2"
      shift 2
      ;;
    --binary)
      if [ "$#" -lt 2 ]; then
        echo "error: --binary requires a value" >&2
        exit 2
      fi
      binary_path="$2"
      shift 2
      ;;
    --output)
      if [ "$#" -lt 2 ]; then
        echo "error: --output requires a value" >&2
        exit 2
      fi
      output_app="$2"
      shift 2
      ;;
    --version)
      if [ "$#" -lt 2 ]; then
        echo "error: --version requires a value" >&2
        exit 2
      fi
      app_version="$2"
      shift 2
      ;;
    --build-number)
      if [ "$#" -lt 2 ]; then
        echo "error: --build-number requires a value" >&2
        exit 2
      fi
      build_number="$2"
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

case "$configuration" in
  debug | release) ;;
  *)
    echo "error: unsupported configuration '$configuration' (expected debug or release)" >&2
    exit 2
    ;;
esac

if [ "$(uname -s)" != "Darwin" ]; then
  echo "error: Foldclip.app can only be bundled and signed on macOS" >&2
  exit 1
fi

case "$output_app" in
  *.app) ;;
  *)
    echo "error: --output path must end with .app (got: $output_app)" >&2
    exit 2
    ;;
esac

if [ -z "$app_version" ]; then
  app_version=$(sed -n 's/^version = "\([^"]*\)"/\1/p' "$repo_root/core/Cargo.toml" | head -n 1)
  if [ -z "$app_version" ]; then
    app_version="0.1.0"
  fi
fi

if [ -z "$binary_path" ]; then
  if [ ! -d "$repo_root/apps/macos/Vendor/FoldclipFFI.xcframework" ] || \
     [ ! -f "$repo_root/apps/macos/Sources/FoldclipCoreBridge/Generated/foldclip_ffi.swift" ]; then
    echo "error: prebuilt macOS FFI artifacts are missing under apps/macos/." >&2
    echo "Run 'scripts/fetch-macos-ffi.sh' first." >&2
    exit 1
  fi

  swift build --package-path "$repo_root/apps/macos" -c "$configuration" -Xswiftc -warnings-as-errors
  bin_dir=$(swift build --package-path "$repo_root/apps/macos" -c "$configuration" -Xswiftc -warnings-as-errors --show-bin-path)
  binary_path="$bin_dir/FoldclipApp"
fi

if [ ! -f "$binary_path" ]; then
  echo "error: FoldclipApp binary not found at: $binary_path" >&2
  exit 1
fi

icon_path="$repo_root/apps/macos/Resources/AppIcon.icns"
if [ ! -f "$icon_path" ]; then
  echo "error: app icon not found at: $icon_path" >&2
  echo "Run 'scripts/build-macos-app-icon.sh' first." >&2
  exit 1
fi

output_parent=$(dirname "$output_app")
mkdir -p "$output_parent"
output_parent=$(cd "$output_parent" && pwd)
output_app="$output_parent/$(basename "$output_app")"

rm -rf "$output_app"
contents_dir="$output_app/Contents"
macos_dir="$contents_dir/MacOS"
resources_dir="$contents_dir/Resources"
mkdir -p "$macos_dir" "$resources_dir"

cp "$binary_path" "$macos_dir/FoldclipApp"
chmod 755 "$macos_dir/FoldclipApp"
cp "$icon_path" "$resources_dir/AppIcon.icns"

printf 'APPL????' > "$contents_dir/PkgInfo"

cat > "$contents_dir/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key>
    <string>en</string>
    <key>CFBundleDisplayName</key>
    <string>Foldclip</string>
    <key>CFBundleExecutable</key>
    <string>FoldclipApp</string>
    <key>CFBundleIconFile</key>
    <string>AppIcon</string>
    <key>CFBundleIdentifier</key>
    <string>com.foldclip.app</string>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>CFBundleName</key>
    <string>Foldclip</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>${app_version}</string>
    <key>CFBundleVersion</key>
    <string>${build_number}</string>
    <key>LSApplicationCategoryType</key>
    <string>public.app-category.utilities</string>
    <key>LSMinimumSystemVersion</key>
    <string>14.0</string>
    <key>LSUIElement</key>
    <true/>
    <key>NSHighResolutionCapable</key>
    <true/>
</dict>
</plist>
EOF

plutil -lint "$contents_dir/Info.plist" >/dev/null
if [ -n "${CODESIGN_IDENTITY:-}" ]; then
  codesign --force --deep --sign "$CODESIGN_IDENTITY" "$output_app"
  signature="signed with $CODESIGN_IDENTITY"
else
  codesign --force --deep --sign - "$output_app"
  signature="ad-hoc signed"
fi
codesign --verify --deep --strict --verbose=2 "$output_app"
requirement=$(codesign -d -r- "$output_app" 2>&1)
echo "$requirement"
if [ -n "${CODESIGN_IDENTITY:-}" ] && ! grep -F 'certificate leaf = H"' <<<"$requirement"; then
  echo "error: $output_app is not bound to the $CODESIGN_IDENTITY certificate leaf" >&2
  exit 1
fi

echo "Bundled and $signature $output_app (version $app_version, build $build_number)"
