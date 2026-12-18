#!/usr/bin/env bash
# Fetch the prebuilt macOS arm64 `FoldclipFFI.xcframework` and `foldclip_ffi.swift` bindings for
# local SwiftPM builds (`swift build` / `swift test`) without compiling Rust.
#
# By default the bindings come from the latest successful GitHub Actions `ci.yml` run for the
# current branch (requires gh authentication). On `main`, CI does not re-run after merge, so the
# script resolves the run for the most recently merged PR's head commit instead. Pass `--release <tag>` to
# download the `FoldclipFFI.xcframework.zip` asset and verify its published SHA-256 checksum from
# the public GitHub Release (no authentication required, assets do not expire).
#
# Usage:
#   scripts/fetch-macos-ffi.sh --release <tag>
#   scripts/fetch-macos-ffi.sh [--run-id <id>] [--branch <branch>]
#
# Options:
#   --release <tag>    Download `FoldclipFFI.xcframework.zip` and `.sha256` from the public
#                      cuminlo/foldclip GitHub Release <tag> (e.g. v0.1.0)
#   --run-id <id>      Download `macos-ffi-arm64` from a specific `ci.yml` GitHub Actions run ID
#   --branch <branch>  Download from the latest successful `ci.yml` run on <branch>
#                      (defaults to the current git branch, falling back to `main`; on `main`,
#                      resolves the CI run for the merged PR's head commit)
#   -h, --help         Show this help message
#
# Examples:
#   scripts/fetch-macos-ffi.sh --release v0.1.0
#   scripts/fetch-macos-ffi.sh
#   scripts/fetch-macos-ffi.sh --branch main
#   scripts/fetch-macos-ffi.sh --run-id 1234567890
set -euo pipefail

usage() {
  awk 'NR==1{next} /^#/{sub(/^# ?/, ""); print; next} {exit}' "$0"
}

release_tag=""
release_explicit=0
run_id=""
branch=""
branch_explicit=0

while [ "$#" -gt 0 ]; do
  case "$1" in
    --release)
      if [ "$#" -lt 2 ]; then
        echo "error: --release requires a value" >&2
        exit 2
      fi
      release_tag="$2"
      release_explicit=1
      shift 2
      ;;
    --run-id)
      if [ "$#" -lt 2 ]; then
        echo "error: --run-id requires a value" >&2
        exit 2
      fi
      run_id="$2"
      shift 2
      ;;
    --branch)
      if [ "$#" -lt 2 ]; then
        echo "error: --branch requires a value" >&2
        exit 2
      fi
      branch="$2"
      branch_explicit=1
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

if [ "$release_explicit" -eq 1 ] && [ -z "$release_tag" ]; then
  echo "error: --release requires a non-empty tag" >&2
  exit 2
fi

if [ "$release_explicit" -eq 1 ] && { [ -n "$run_id" ] || [ "$branch_explicit" -eq 1 ]; }; then
  echo "error: --release cannot be combined with --run-id or --branch" >&2
  exit 2
fi

repo_root=$(cd "$(dirname "$0")/.." && pwd)
cd "$repo_root"

tmp_dir=$(mktemp -d)
trap 'rm -rf "$tmp_dir"' EXIT

if [ "$release_explicit" -eq 1 ]; then
  if ! command -v curl >/dev/null 2>&1; then
    echo "error: curl is required to download release artifacts." >&2
    exit 1
  fi

  release_repo="cuminlo/foldclip"
  release_url="https://github.com/${release_repo}/releases/download/${release_tag}"
  ffi_zip_name="FoldclipFFI.xcframework.zip"
  ffi_checksum_name="${ffi_zip_name}.sha256"

  download_release_asset() {
    local asset_name="$1"
    local asset_url="$release_url/$asset_name"
    if ! curl --fail --silent --show-error --location --retry 3 \
      --output "$tmp_dir/$asset_name" "$asset_url"; then
      echo "error: failed to download $asset_url" >&2
      exit 1
    fi
  }

  echo "Downloading ${ffi_zip_name} from ${release_repo} release ${release_tag}..."
  download_release_asset "$ffi_zip_name"
  download_release_asset "$ffi_checksum_name"

  expected_sha256=$(awk 'NR == 1 { print $1 }' "$tmp_dir/$ffi_checksum_name")
  actual_sha256=$(shasum -a 256 "$tmp_dir/$ffi_zip_name" | awk '{ print $1 }')
  if [ -z "$expected_sha256" ] || [ "$expected_sha256" != "$actual_sha256" ]; then
    echo "error: SHA-256 verification failed for $ffi_zip_name" >&2
    echo "  expected: ${expected_sha256:-<empty>}" >&2
    echo "  actual:   $actual_sha256" >&2
    exit 1
  fi
  echo "Verified $ffi_zip_name SHA-256: $actual_sha256"

  artifacts_dir="$tmp_dir/extracted"
  mkdir -p "$artifacts_dir"
  if ! ditto -x -k "$tmp_dir/$ffi_zip_name" "$artifacts_dir"; then
    echo "error: failed to extract $ffi_zip_name" >&2
    exit 1
  fi
else
  if ! command -v gh >/dev/null 2>&1; then
    echo "error: GitHub CLI (gh) is required. Install it from https://cli.github.com/" >&2
    exit 1
  fi

  if ! gh auth status >/dev/null 2>&1; then
    echo "error: gh is not authenticated. Run 'gh auth login' first." >&2
    exit 1
  fi

  find_latest_success_run() {
    local target_branch="$1"
    if [ "$target_branch" = "main" ]; then
      # main 合并不再触发 CI；按合并时间倒序查询最近合并 PR 的 head commit（不依赖 merge commit 拓扑）。
      local head_oid=""
      while IFS= read -r head_oid; do
        [ -n "$head_oid" ] || continue
        local run_id=""
        run_id=$(gh run list --workflow ci.yml --commit "$head_oid" --status success --limit 1 \
          --json databaseId --jq '.[0].databaseId // empty')
        if [ -n "$run_id" ]; then
          printf '%s\n' "$run_id"
          return 0
        fi
      done < <(gh pr list --state merged --base main --limit 20 \
        --json mergedAt,headRefOid --jq 'sort_by(.mergedAt) | reverse | .[].headRefOid' 2>/dev/null || true)

      # Fallback for repositories whose local main still records merge commits.
      head_oid=$(git rev-parse --verify --quiet "refs/remotes/origin/main^2" 2>/dev/null || true)
      if [ -z "$head_oid" ]; then
        head_oid=$(git rev-parse --verify --quiet "refs/heads/main^2" 2>/dev/null || true)
      fi
      if [ -z "$head_oid" ]; then
        return 0
      fi
      gh run list --workflow ci.yml --commit "$head_oid" --status success --limit 1 \
        --json databaseId --jq '.[0].databaseId // empty'
      return
    fi
    gh run list --workflow ci.yml --branch "$target_branch" --status success --limit 1 \
      --json databaseId --jq '.[0].databaseId // empty'
  }

  if [ -z "$run_id" ]; then
    if [ "$branch_explicit" -eq 0 ]; then
      branch=$(git rev-parse --abbrev-ref HEAD 2>/dev/null || echo "main")
      if [ "$branch" = "HEAD" ] || [ -z "$branch" ]; then
        branch="main"
      fi
    fi

    run_id=$(find_latest_success_run "$branch")
    if [ -z "$run_id" ] && [ "$branch_explicit" -eq 0 ] && [ "$branch" != "main" ]; then
      echo "No successful CI run found on branch '$branch'; falling back to 'main'..."
      branch="main"
      run_id=$(find_latest_success_run "$branch")
    fi

    if [ -z "$run_id" ]; then
      echo "error: no successful ci.yml run found for branch '$branch'. Pass --run-id <id> or --release <tag>." >&2
      exit 1
    fi
  fi

  echo "Downloading macos-ffi-arm64 from CI run $run_id..."
  gh run download "$run_id" --name macos-ffi-arm64 --dir "$tmp_dir"
  artifacts_dir="$tmp_dir"
fi

xcframework_src="$artifacts_dir/FoldclipFFI.xcframework"
swift_src="$artifacts_dir/foldclip_ffi.swift"

if [ ! -d "$xcframework_src" ] || [ ! -f "$swift_src" ]; then
  echo "error: downloaded artifact is missing FoldclipFFI.xcframework or foldclip_ffi.swift" >&2
  ls -la "$artifacts_dir" >&2
  exit 1
fi

vendor_dir="$repo_root/apps/macos/Vendor"
generated_dir="$repo_root/apps/macos/Sources/FoldclipCoreBridge/Generated"
mkdir -p "$vendor_dir" "$generated_dir"

rm -rf "$vendor_dir/FoldclipFFI.xcframework"
cp -R "$xcframework_src" "$vendor_dir/FoldclipFFI.xcframework"
cp "$swift_src" "$generated_dir/foldclip_ffi.swift"

echo "Installed prebuilt FFI artifacts:"
echo "  - apps/macos/Vendor/FoldclipFFI.xcframework"
echo "  - apps/macos/Sources/FoldclipCoreBridge/Generated/foldclip_ffi.swift"
echo ""
echo "Next steps:"
echo "  swift build --package-path apps/macos"
echo "  swift test --package-path apps/macos -Xswiftc -warnings-as-errors"
