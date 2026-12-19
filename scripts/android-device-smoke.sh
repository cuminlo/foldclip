#!/usr/bin/env bash
# Download or use a CI Android APK, install it on a connected arm64 device and print the manual
# smoke checklist for the Foldclip Android client.
#
# Inspect CI status/failures first with:
#   scripts/ci-failure.sh [--wait-all] [run-id]
#
# Usage:
#   scripts/android-device-smoke.sh [--run-id <id>] [--apk <path>] [--skip-install]
#
# Options:
#   --run-id <id>   Download `android-apk-arm64` from the given `ci.yml` run into build/android-apk
#   --apk <path>    Use an existing local APK (defaults to build/android-apk/app-debug.apk)
#   --skip-install  Print the checklist without downloading, verifying or touching adb
#   -h, --help      Show this help message
#
# Examples:
#   scripts/ci-failure.sh
#   scripts/android-device-smoke.sh --run-id 1234567890
#   scripts/android-device-smoke.sh --apk build/android-apk/app-debug.apk
set -euo pipefail

usage() {
  awk 'NR==1{next} /^#/{sub(/^# ?/, ""); print; next} {exit}' "$0"
}

run_id=""
apk=""
skip_install=0

while [ "$#" -gt 0 ]; do
  case "$1" in
    --run-id)
      if [ "$#" -lt 2 ]; then
        echo "error: --run-id requires a value" >&2
        exit 2
      fi
      run_id="$2"
      shift 2
      ;;
    --apk)
      if [ "$#" -lt 2 ]; then
        echo "error: --apk requires a value" >&2
        exit 2
      fi
      apk="$2"
      shift 2
      ;;
    --skip-install)
      skip_install=1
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

if [ "$skip_install" -eq 0 ] && [ -n "$run_id" ] && [ -n "$apk" ]; then
  echo "error: --run-id and --apk cannot be combined" >&2
  exit 2
fi

repo_root=$(cd "$(dirname "$0")/.." && pwd)
cd "$repo_root"

print_checklist() {
  cat <<'EOF'
Manual device smoke checklist:
  1. Permissions: grant MANAGE_EXTERNAL_STORAGE on first launch and confirm the default
     Sync Folder Documents/foldclip opens; revoke it and confirm the app degrades gracefully.
  2. Channel 1: return to Foldclip and copy new text from another app; History adds it once and
     copying from Foldclip itself does not create a duplicate echo.
  3. Channel 2: tap the Quick Settings tile; the trampoline briefly focuses, captures the
     clipboard, returns to the previous app and shows a Toast.
  4. Channel 3: share text/image from another app to Foldclip and save it to History or Snippets.
  5. Channel 4 (optional): grant POST_NOTIFICATIONS, enable the notification bar entry, verify the
     ongoing notification appears showing the latest clip preview, its "copy latest" action puts
     the newest clip on the clipboard (paste it in another app), its "capture" action saves the
     clipboard and tapping it opens the app; disable notifications and confirm the entry disables
     without a crash.
  6. Channel 5 (optional): enable Shizuku, grant access and verify background capture; stop or
     revoke Shizuku and confirm the app falls back to normal channels without a crash.
  7. Sync/reconcile: change a file in the Sync Folder, return to the app and confirm the list
     refreshes; switch to a new Sync Folder and confirm the old directory is untouched while a new
     Local Cache is used; verify Local Cache/preferences are never written inside the Sync Folder.
  8. Memory/preview: scroll History/Snippets and open a preview; background the app for >15s (or
     trigger a trim-memory callback), return and confirm caches are released without a crash.
EOF
}

if [ "$skip_install" -eq 1 ]; then
  print_checklist
  exit 0
fi

if [ -n "$run_id" ]; then
  if ! command -v gh >/dev/null 2>&1; then
    echo "error: GitHub CLI (gh) is required to download the CI APK." >&2
    exit 1
  fi
  if ! gh auth status >/dev/null 2>&1; then
    echo "error: gh is not authenticated. Run 'gh auth login' first." >&2
    exit 1
  fi
  mkdir -p build/android-apk
  echo "Downloading android-apk-arm64 from CI run ${run_id}..."
  gh run download "$run_id" --name android-apk-arm64 --dir build/android-apk
  apk="build/android-apk/app-debug.apk"
fi

if [ -z "$apk" ]; then
  apk="build/android-apk/app-debug.apk"
fi

if [ ! -f "$apk" ]; then
  echo "error: APK not found at $apk" >&2
  echo "Download it with: gh run download <run-id> --name android-apk-arm64 --dir build/android-apk" >&2
  exit 1
fi

checksum_file="${apk}.sha256"
if [ -f "$checksum_file" ]; then
  expected_sha256=$(awk 'NR == 1 { print $1 }' "$checksum_file")
  if command -v shasum >/dev/null 2>&1; then
    actual_sha256=$(shasum -a 256 "$apk" | awk '{ print $1 }')
  else
    actual_sha256=$(sha256sum "$apk" | awk '{ print $1 }')
  fi
  if [ -z "$expected_sha256" ] || [ "$expected_sha256" != "$actual_sha256" ]; then
    echo "error: SHA-256 verification failed for $apk" >&2
    echo "  expected: ${expected_sha256:-<empty>}" >&2
    echo "  actual:   $actual_sha256" >&2
    exit 1
  fi
  echo "Verified $apk SHA-256: $actual_sha256"
fi

if ! command -v adb >/dev/null 2>&1; then
  echo "error: adb is required to install $apk. Install Android platform-tools or pass --skip-install." >&2
  exit 1
fi

device_state=$(adb get-state 2>/dev/null || true)
if [ "$device_state" != "device" ]; then
  echo "error: no authorized Android device connected (adb get-state: ${device_state:-unknown})." >&2
  echo "Connect an arm64 device with USB debugging enabled and authorize this computer." >&2
  exit 1
fi

echo "Installing $apk with adb install -r..."
adb install -r "$apk"
echo "Launching com.foldclip.app/.MainActivity..."
adb shell am start -W -n com.foldclip.app/.MainActivity >/dev/null
echo "Installed and launched Foldclip."
print_checklist
