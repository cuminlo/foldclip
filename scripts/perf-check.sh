#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BASELINE_PATH="$ROOT/perf/baseline.json"
MODE="check"
SCENARIO="all"
RUNS=1
IDLE_SECONDS=""

usage() {
  cat <<'EOF'
Usage: scripts/perf-check.sh [options]

Runs the macOS release performance measurements and compares them with
perf/baseline.json. Any measured metric above baseline * 1.2 fails.

Options:
  --update-baseline     Regenerate perf/baseline.json from this machine.
  --measure-only        Run measurements and print the report without comparing.
  --scenario NAME       ui, coldStart, idle, or all (default: all).
  --runs N              Run N times and compare the median of each metric (default: 1).
  --idle-seconds SEC    Override the idle RSS observation window (default: 600,
                        or the baseline's idleWindowSeconds in check mode).
  --baseline PATH       Compare against PATH instead of perf/baseline.json.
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
    --scenario)
      SCENARIO="${2:-}"
      shift 2
      ;;
    --runs)
      RUNS="${2:-}"
      shift 2
      ;;
    --idle-seconds)
      IDLE_SECONDS="${2:-}"
      shift 2
      ;;
    --baseline)
      BASELINE_PATH="${2:-}"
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

case "$SCENARIO" in
  ui|coldStart|idle|all) ;;
  *)
    echo "perf-check: invalid scenario: $SCENARIO" >&2
    exit 2
    ;;
esac

if [[ ! "$RUNS" =~ ^[1-9][0-9]*$ ]]; then
  echo "perf-check: --runs must be a positive integer" >&2
  exit 2
fi

if [[ -n "$IDLE_SECONDS" ]] && [[ ! "$IDLE_SECONDS" =~ ^[0-9]+([.][0-9]+)?$ ]]; then
  echo "perf-check: --idle-seconds must be a non-negative number" >&2
  exit 2
fi

if [[ "$MODE" == "update" && "$SCENARIO" != "all" ]]; then
  echo "perf-check: --update-baseline requires --scenario all" >&2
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

RUNNER="${FOLDCLIP_PERF_RUNNER:-auto}"
if [[ "$RUNNER" == "auto" ]]; then
  DEVELOPER_DIR="$(xcode-select -p 2>/dev/null || true)"
  if [[ -d "$DEVELOPER_DIR/Platforms/MacOSX.platform/Developer/Library/Frameworks/XCTest.framework" ]]; then
    RUNNER="xctest"
  else
    RUNNER="executable"
  fi
fi
if [[ "$RUNNER" != "xctest" && "$RUNNER" != "executable" ]]; then
  echo "perf-check: FOLDCLIP_PERF_RUNNER must be auto, xctest, or executable" >&2
  exit 2
fi

TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

if [[ "$SCENARIO" == "all" ]]; then
  SCENARIOS=(ui coldStart idle)
else
  SCENARIOS=("$SCENARIO")
fi

run_measurement() {
  local scenario="$1"
  local output="$2"
  local log="$3"
  rm -f "$output"
  if [[ "$RUNNER" == "xctest" ]]; then
    if ! FOLDCLIP_PERF_OUTPUT="$output" \
         FOLDCLIP_PERF_SCENARIO="$scenario" \
         FOLDCLIP_PERF_IDLE_SECONDS="$IDLE_SECONDS" \
         swift test --package-path "$ROOT/apps/macos" -c release \
           --filter FoldclipPerformanceTests/testEmitPerformanceReport >"$log" 2>&1; then
      cat "$log" >&2
      return 1
    fi
  else
    if ! FOLDCLIP_PERF_OUTPUT="$output" \
         FOLDCLIP_PERF_SCENARIO="$scenario" \
         FOLDCLIP_PERF_IDLE_SECONDS="$IDLE_SECONDS" \
         swift run --package-path "$ROOT/apps/macos" -c release FoldclipPerf >"$log" 2>&1; then
      cat "$log" >&2
      return 1
    fi
  fi
  if [[ ! -s "$output" ]]; then
    echo "perf-check: performance runner ($RUNNER) did not write $output" >&2
    cat "$log" >&2
    return 1
  fi
}

for ((run = 1; run <= RUNS; run++)); do
  for scenario in "${SCENARIOS[@]}"; do
    run_measurement "$scenario" "$TMP_DIR/run-$run-$scenario.json" "$TMP_DIR/run-$run-$scenario.log"
  done
done

REPORT_PATH="$TMP_DIR/report.json"
python3 - "$RUNS" "$TMP_DIR" "$REPORT_PATH" "$SCENARIO" "${SCENARIOS[@]}" <<'PY'
import json
import os
import sys

runs = int(sys.argv[1])
tmp_dir = sys.argv[2]
report_path = sys.argv[3]
requested_scenario = sys.argv[4]
scenarios = sys.argv[5:]

metrics = {}
idle_window_seconds = None
for scenario in scenarios:
    reports = []
    for index in range(1, runs + 1):
        path = os.path.join(tmp_dir, f"run-{index}-{scenario}.json")
        with open(path, encoding="utf-8") as handle:
            reports.append(json.load(handle))
    if idle_window_seconds is None:
        idle_window_seconds = reports[0]["idleWindowSeconds"]
    keys = sorted({key for report in reports for key in report["metrics"]})
    for key in keys:
        values = sorted(
            float(report["metrics"][key])
            for report in reports
            if report["metrics"].get(key) is not None
        )
        if len(values) != runs:
            print(f"perf-check: metric {key} missing from one of the {runs} runs", file=sys.stderr)
            sys.exit(2)
        middle = len(values) // 2
        if len(values) % 2 == 1:
            median = values[middle]
        else:
            median = (values[middle - 1] + values[middle]) / 2.0
        metrics[key] = int(round(median)) if key.endswith("Bytes") else median

combined = {
    "scenario": requested_scenario,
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
  python3 - "$BASELINE_PATH" "$REPORT_PATH" "$IDLE_SECONDS" <<'PY'
import datetime
import json
import os
import platform
import sys
import tempfile

baseline_path, report_path, idle_seconds = sys.argv[1:4]
with open(report_path, encoding="utf-8") as handle:
    report = json.load(handle)
required = ["panelOpenMs", "searchMs", "captureMs", "coldStartRSSBytes", "idleRSSBytes"]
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
    "thresholdRatio": 1.2,
    "metrics": report["metrics"],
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

python3 - "$BASELINE_PATH" "$REPORT_PATH" "$SCENARIO" <<'PY'
import json
import sys

baseline_path, report_path, scenario = sys.argv[1:4]
with open(baseline_path, encoding="utf-8") as handle:
    baseline = json.load(handle)
with open(report_path, encoding="utf-8") as handle:
    report = json.load(handle)

if baseline.get("schemaVersion") != 1:
    print(f"perf-check: unsupported baseline schemaVersion in {baseline_path}", file=sys.stderr)
    sys.exit(2)
ratio = float(baseline.get("thresholdRatio", 1.2))
baseline_metrics = baseline.get("metrics", {})
measured_metrics = report.get("metrics", {})

all_keys = ["panelOpenMs", "searchMs", "captureMs", "coldStartRSSBytes", "idleRSSBytes"]
if scenario == "all":
    missing = [key for key in all_keys if measured_metrics.get(key) is None]
    if missing:
        print(f"perf-check: report missing metrics: {', '.join(missing)}", file=sys.stderr)
        sys.exit(2)

failed = []
compared = 0
for key in all_keys:
    measured = measured_metrics.get(key)
    if measured is None:
        continue
    expected = baseline_metrics.get(key)
    if expected is None:
        print(f"perf-check: baseline missing metric {key}", file=sys.stderr)
        sys.exit(2)
    limit = float(expected) * ratio
    passed = float(measured) <= limit
    compared += 1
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
print(f"perf-check: {compared} metric(s) within {ratio}x baseline")
PY
