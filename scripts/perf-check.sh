#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BASELINE_PATH="$ROOT/perf/baseline.json"
MODE="check"
IDLE_SECONDS=""
REQUIRED_METRICS=(panelOpenMs searchMs captureMs coldStartRSSBytes idleRSSBytes)

usage() {
  cat <<'EOF'
Usage: scripts/perf-check.sh [options]

Runs the macOS release performance measurements and compares them with
perf/baseline.json. Latency metrics use the minimum of five release runs;
any measured metric above baseline * 1.2 fails.

Options:
  --update-baseline     Regenerate perf/baseline.json from this machine
                        (requires the full 600 second idle window).
  --measure-only        Run measurements and print the report without comparing.
  --idle-seconds SEC    Override the idle RSS observation window (default: 600,
                        or the baseline's idleWindowSeconds in check mode).
  -h, --help            Show this help.
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --update-baseline)
      MODE="update"
      shift
      ;;
    --measure-only)
      MODE="measure"
      shift
      ;;
    --idle-seconds)
      if [[ $# -lt 2 ]]; then
        echo "perf-check: --idle-seconds requires a value" >&2
        exit 2
      fi
      IDLE_SECONDS="$2"
      shift 2
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "perf-check: unknown argument: $1" >&2
      usage >&2
      exit 2
      ;;
  esac
done

if [[ -n "$IDLE_SECONDS" ]] && [[ ! "$IDLE_SECONDS" =~ ^[0-9]+([.][0-9]+)?$ ]]; then
  echo "perf-check: --idle-seconds must be a non-negative number" >&2
  exit 2
fi

if [[ -z "$IDLE_SECONDS" ]]; then
  if [[ "$MODE" == "check" ]]; then
    if [[ ! -f "$BASELINE_PATH" ]]; then
      echo "perf-check: baseline not found at $BASELINE_PATH; run scripts/perf-check.sh --update-baseline" >&2
      exit 2
    fi
    IDLE_SECONDS="$(python3 - "$BASELINE_PATH" <<'PY'
import json
import sys

try:
    with open(sys.argv[1], encoding="utf-8") as handle:
        baseline = json.load(handle)
    print(float(baseline.get("idleWindowSeconds", 600)))
except Exception as exc:
    print(f"perf-check: cannot read baseline {sys.argv[1]}: {exc}", file=sys.stderr)
    sys.exit(2)
PY
)"
  else
    IDLE_SECONDS="600"
  fi
fi

if [[ "$MODE" == "update" ]] && [[ ! "$IDLE_SECONDS" =~ ^600([.]0+)?$ ]]; then
  echo "perf-check: --update-baseline requires the full 600 second idle window" >&2
  exit 2
fi

TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

LATENCY_RUNS=5

PERF_BUILD_LOG="$TMP_DIR/build.log"
if ! swift build --package-path "$ROOT/apps/macos" -c release --product FoldclipPerf >"$PERF_BUILD_LOG" 2>&1; then
  cat "$PERF_BUILD_LOG" >&2
  exit 1
fi
PERF_BIN="$(swift build --package-path "$ROOT/apps/macos" -c release --show-bin-path)/FoldclipPerf"

run_measurement() {
  local scenario="$1"
  local output="$2"
  local log="$3"
  rm -f "$output"
  if ! FOLDCLIP_PERF_OUTPUT="$output" \
       FOLDCLIP_PERF_SCENARIO="$scenario" \
       FOLDCLIP_PERF_IDLE_SECONDS="$IDLE_SECONDS" \
       "$PERF_BIN" >"$log" 2>&1; then
    cat "$log" >&2
    return 1
  fi
  if [[ ! -s "$output" ]]; then
    echo "perf-check: FoldclipPerf did not write $output" >&2
    cat "$log" >&2
    return 1
  fi
}

for ((index = 0; index < LATENCY_RUNS; index++)); do
  run_measurement ui "$TMP_DIR/ui-$index.json" "$TMP_DIR/ui-$index.log"
done
run_measurement coldStart "$TMP_DIR/coldStart.json" "$TMP_DIR/coldStart.log"
run_measurement idle "$TMP_DIR/idle.json" "$TMP_DIR/idle.log"

REPORT_PATH="$TMP_DIR/report.json"
python3 - "$TMP_DIR" "$REPORT_PATH" "$LATENCY_RUNS" <<'PY'
import json
import os
import sys

tmp_dir, report_path, latency_runs = sys.argv[1], sys.argv[2], int(sys.argv[3])

def load(name):
    with open(os.path.join(tmp_dir, f"{name}.json"), encoding="utf-8") as handle:
        return json.load(handle)

ui_metrics = {"panelOpenMs": [], "searchMs": [], "captureMs": []}
for index in range(latency_runs):
    report = load(f"ui-{index}")
    for key in ui_metrics:
        value = report["metrics"].get(key)
        if value is None:
            print(f"perf-check: missing latency metric {key}", file=sys.stderr)
            sys.exit(2)
        ui_metrics[key].append(value)

metrics = {key: min(values) for key, values in ui_metrics.items()}
cold_start = load("coldStart")
idle = load("idle")
for report in (cold_start, idle):
    for key, value in report["metrics"].items():
        if value is not None:
            metrics[key] = value
idle_window_seconds = idle["idleWindowSeconds"]

combined = {
    "scenario": "all",
    "idleWindowSeconds": idle_window_seconds,
    "metrics": metrics,
}

with open(report_path, "w", encoding="utf-8") as handle:
    json.dump(combined, handle, indent=2, sort_keys=True)
    handle.write("\n")
PY

if [[ "$MODE" == "measure" ]]; then
  cat "$REPORT_PATH"
  exit 0
fi

if [[ "$MODE" == "update" ]]; then
  mkdir -p "$(dirname "$BASELINE_PATH")"
  python3 - "$BASELINE_PATH" "$REPORT_PATH" "$IDLE_SECONDS" "${REQUIRED_METRICS[@]}" <<'PY'
import datetime
import json
import os
import platform
import sys
import tempfile

baseline_path, report_path, idle_seconds, *required = sys.argv[1:]
with open(report_path, encoding="utf-8") as handle:
    report = json.load(handle)
missing = [key for key in required if report["metrics"].get(key) is None]
if missing:
    print(f"perf-check: cannot write baseline; missing metrics: {', '.join(missing)}", file=sys.stderr)
    sys.exit(2)
baseline = {
    "schemaVersion": 1,
    "generatedAt": datetime.datetime.now(datetime.timezone.utc)
    .replace(microsecond=0)
    .isoformat()
    .replace("+00:00", "Z"),
    "platform": f"{platform.system()} {platform.release()} {platform.machine()}",
    "configuration": "release",
    "idleWindowSeconds": float(idle_seconds),
    "metrics": {key: report["metrics"][key] for key in required},
}
directory = os.path.dirname(baseline_path) or "."
fd, temp_path = tempfile.mkstemp(dir=directory, prefix=".baseline-", suffix=".json")
try:
    with os.fdopen(fd, "w", encoding="utf-8") as handle:
        json.dump(baseline, handle, indent=2, sort_keys=True)
        handle.write("\n")
    os.chmod(temp_path, 0o644)
    os.replace(temp_path, baseline_path)
except Exception:
    if os.path.exists(temp_path):
        os.unlink(temp_path)
    raise
PY
  echo "perf-check: wrote baseline to $BASELINE_PATH"
  cat "$BASELINE_PATH"
  exit 0
fi

python3 - "$BASELINE_PATH" "$REPORT_PATH" "${REQUIRED_METRICS[@]}" <<'PY'
import json
import sys

baseline_path, report_path, *required = sys.argv[1:]
with open(baseline_path, encoding="utf-8") as handle:
    baseline = json.load(handle)
with open(report_path, encoding="utf-8") as handle:
    report = json.load(handle)

if baseline.get("schemaVersion") != 1:
    print(f"perf-check: unsupported baseline schemaVersion in {baseline_path}", file=sys.stderr)
    sys.exit(2)
ratio = 1.2
baseline_metrics = baseline.get("metrics", {})
measured_metrics = report.get("metrics", {})

missing = [key for key in required if measured_metrics.get(key) is None]
if missing:
    print(f"perf-check: report missing metrics: {', '.join(missing)}", file=sys.stderr)
    sys.exit(2)

failed = []
for key in required:
    measured = measured_metrics[key]
    expected = baseline_metrics.get(key)
    if expected is None:
        print(f"perf-check: baseline missing metric {key}", file=sys.stderr)
        sys.exit(2)
    limit = float(expected) * ratio
    passed = float(measured) <= limit
    if key.endswith("Bytes"):
        label = f"{measured / 1048576:.2f} MiB ({int(measured)} bytes)"
        expected_label = f"{float(expected) / 1048576:.2f} MiB ({int(expected)} bytes)"
        limit_label = f"{limit / 1048576:.2f} MiB"
    else:
        label = f"{float(measured):.3f} ms"
        expected_label = f"{float(expected):.3f} ms"
        limit_label = f"{limit:.3f} ms"
    status = "PASS" if passed else "FAIL"
    print(f"{key}: {label} (baseline {expected_label}, limit {limit_label}) {status}")
    if not passed:
        failed.append(key)

if failed:
    print(f"perf-check: {len(failed)} metric(s) above {ratio}x baseline: {', '.join(failed)}", file=sys.stderr)
    sys.exit(1)
print(f"perf-check: {len(required)} metric(s) within {ratio}x baseline")
PY
