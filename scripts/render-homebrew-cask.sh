#!/usr/bin/env bash
# Render the Homebrew Cask definition (`Casks/foldclip.rb`) for a macOS arm64 release.
#
# Usage:
#   scripts/render-homebrew-cask.sh --version <semver> --sha256 <hex> --output <path>
#                                   [--release-repo <owner/repo>] [--tag-prefix <prefix>]
#
# Options:
#   --version <semver>           Release version without leading 'v' (required)
#   --sha256 <hex>               64-character hex SHA-256 of Foldclip-<version>-arm64.zip (required)
#   --output <path>              Destination file path for foldclip.rb (required)
#   --release-repo <owner/repo>  GitHub repo hosting the Release zip (default: cuminlo/foldclip)
#   --tag-prefix <prefix>        Release tag prefix before <version> (default: v)
#   -h, --help                   Show this help message
set -euo pipefail

usage() {
  awk 'NR==1{next} /^#/{sub(/^# ?/, ""); print; next} {exit}' "$0"
}

version=""
sha256=""
output_path=""
release_repo="cuminlo/foldclip"
tag_prefix="v"

while [ "$#" -gt 0 ]; do
  case "$1" in
    --version)
      if [ "$#" -lt 2 ]; then
        echo "error: --version requires a value" >&2
        exit 2
      fi
      version="$2"
      shift 2
      ;;
    --sha256)
      if [ "$#" -lt 2 ]; then
        echo "error: --sha256 requires a value" >&2
        exit 2
      fi
      sha256="$2"
      shift 2
      ;;
    --output)
      if [ "$#" -lt 2 ]; then
        echo "error: --output requires a value" >&2
        exit 2
      fi
      output_path="$2"
      shift 2
      ;;
    --release-repo)
      if [ "$#" -lt 2 ]; then
        echo "error: --release-repo requires a value" >&2
        exit 2
      fi
      release_repo="$2"
      shift 2
      ;;
    --tag-prefix)
      if [ "$#" -lt 2 ]; then
        echo "error: --tag-prefix requires a value" >&2
        exit 2
      fi
      tag_prefix="$2"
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

if [ -z "$version" ] || [ -z "$sha256" ] || [ -z "$output_path" ]; then
  echo "error: --version, --sha256, and --output are required" >&2
  usage >&2
  exit 2
fi

if [[ ! "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+([.-][0-9A-Za-z.-]+)?$ ]]; then
  echo "error: invalid semver version: '$version'" >&2
  exit 2
fi

sha256=$(printf '%s' "$sha256" | tr '[:upper:]' '[:lower:]')
if [[ ! "$sha256" =~ ^[0-9a-f]{64}$ ]]; then
  echo "error: --sha256 must be a 64-character hex string (got: '$sha256')" >&2
  exit 2
fi

if [[ ! "$release_repo" =~ ^[A-Za-z0-9._-]+/[A-Za-z0-9._-]+$ ]]; then
  echo "error: --release-repo must be in owner/repo format (got: '$release_repo')" >&2
  exit 2
fi

mkdir -p "$(dirname "$output_path")"

cat > "$output_path" <<EOF
cask "foldclip" do
  version "${version}"
  sha256 "${sha256}"

  url "https://github.com/${release_repo}/releases/download/${tag_prefix}#{version}/Foldclip-#{version}-arm64.zip"
  name "Foldclip"
  desc "Cross-platform clipboard & snippet manager built around Folder-as-Database"
  homepage "https://github.com/cuminlo/foldclip"

  depends_on arch: :arm64
  depends_on macos: :sonoma

  app "Foldclip.app"

  postflight_steps do
    run "/usr/bin/xattr", args: ["-dr", "com.apple.quarantine", "{{appdir}}/Foldclip.app"]
  end

  uninstall quit: "com.foldclip.app"

  zap trash: [
    "~/Library/Caches/com.foldclip.app",
    "~/Library/Preferences/com.foldclip.app.plist",
  ]

  caveats <<~EOS
    Foldclip is self-signed and this cask clears com.apple.quarantine during installation.
    The signing certificate stays the same across releases, so the Accessibility grant survives upgrades.
    Upgrading from 0.1.0 (ad-hoc signed) needs the grant once more; macOS does not prompt, so turn Foldclip
    off and on again under System Settings -> Privacy & Security -> Accessibility, then relaunch Foldclip.
    Uninstalling or running --zap only removes the Local Cache and local preferences; your Sync Folder is never touched.
  EOS
end
EOF
