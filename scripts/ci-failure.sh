#!/usr/bin/env bash
# Wait for the latest CI run of the current branch's HEAD and print concise
# failure excerpts (plus check-run annotations when a job fails before running steps).
# Fails fast by default as soon as any job fails; pass --wait-all to wait for all jobs.
# Usage: scripts/ci-failure.sh [--wait-all] [run-id]
set -euo pipefail

wait_all=0
if [ "${1:-}" = "--wait-all" ]; then
  wait_all=1
  shift
fi

if [ "$#" -ge 1 ]; then
  run_id="$1"
else
  branch=$(git rev-parse --abbrev-ref HEAD)
  head_sha=$(git rev-parse HEAD)
  if [ "$branch" = "main" ]; then
    echo "No CI run is created for main HEAD ${head_sha:0:7}; merged PRs are validated by their pull_request run." >&2
    exit 2
  fi
  run_id=""
  for _ in $(seq 1 15); do
    run_id=$(gh run list --workflow ci.yml --branch "$branch" --limit 10 \
      --json databaseId,headSha \
      --jq ".[] | select(.headSha == \"$head_sha\") | .databaseId" | head -1)
    if [ -n "$run_id" ]; then
      break
    fi
    sleep 2
  done
  if [ -z "$run_id" ]; then
    echo "No CI run found for ${branch} @ ${head_sha:0:7}. Push and open/update a PR first." >&2
    exit 2
  fi
fi

run_json=""
while true; do
  run_json=$(gh run view "$run_id" --json status,conclusion,jobs 2>/dev/null || echo "")
  if [ -n "$run_json" ]; then
    run_status=$(printf '%s\n' "$run_json" | jq -r '.status // ""')
    if [ "$run_status" = "completed" ]; then
      break
    fi
    if [ "$wait_all" -eq 0 ]; then
      has_failed_job=$(printf '%s\n' "$run_json" | jq -r '[.jobs[] | select(.conclusion != null and .conclusion != "" and .conclusion != "success" and .conclusion != "skipped")] | length')
      if [ "${has_failed_job:-0}" -gt 0 ]; then
        break
      fi
    fi
  fi
  sleep 5
done

run_status=$(printf '%s\n' "$run_json" | jq -r '.status // "unknown"')
conclusion=$(printf '%s\n' "$run_json" | jq -r '.conclusion // ""')

if [ "$run_status" = "completed" ] && [ "$conclusion" = "success" ]; then
  echo "CI run $run_id: success"
  printf '%s\n' "$run_json" | jq -r '.jobs[] | "  [\(.conclusion)] \(.name)"'
  exit 0
fi

summary_state="${conclusion:-in-progress failure}"
echo "CI run $run_id: $summary_state"
printf '%s\n' "$run_json" | jq -r '.jobs[] | "  [\(.conclusion // .status)] \(.name)"'

print_log_excerpt() {
  local raw_log="$1"
  local cleaned excerpt
  cleaned=$(printf '%s\n' "$raw_log" \
    | perl -pe 's/\e\[[0-9;]*m//g; s/\^\[\[[0-9;]*m//g; s/^\xEF\xBB\xBF//; s/^[^\t]*\t[^\t]*\t//; s/^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9:.]+Z //' || true)
  if [ -n "$cleaned" ]; then
    excerpt=$(printf '%s\n' "$cleaned" | grep -E -A12 '^error|error\[|panicked|FAILED' | head -120 || true)
    if [ -n "$excerpt" ]; then
      printf '%s\n' "$excerpt"
    else
      printf '%s\n' "$cleaned" | tail -60
    fi
  fi
}

repo=$(gh repo view --json nameWithOwner --jq .nameWithOwner 2>/dev/null || true)
failed_job_ids=$(printf '%s\n' "$run_json" \
  | jq -r '.jobs[] | select(.conclusion != null and .conclusion != "" and .conclusion != "success" and .conclusion != "skipped") | .databaseId' || true)

printed_any_job_log=0
if [ -n "$failed_job_ids" ]; then
  while IFS= read -r job_id; do
    [ -z "$job_id" ] && continue
    job_name=$(printf '%s\n' "$run_json" \
      | jq -r ".jobs[] | select(.databaseId == $job_id) | .name")
    if [ -n "$repo" ]; then
      annotations=$(gh api "repos/${repo}/check-runs/${job_id}/annotations" \
        --jq '.[] | "  [\(.annotation_level)] \(.message)"' 2>/dev/null || true)
      if [ -n "$annotations" ]; then
        echo "Annotations for ${job_name}:"
        printf '%s\n' "$annotations"
      fi
    fi
    job_log=$(gh run view "$run_id" --job "$job_id" --log-failed 2>/dev/null || true)
    if [ -n "$job_log" ]; then
      echo "Failed log excerpt for ${job_name}:"
      print_log_excerpt "$job_log"
      printed_any_job_log=1
    fi
  done <<< "$failed_job_ids"
fi

if [ "$printed_any_job_log" -eq 0 ] && [ "$run_status" = "completed" ]; then
  run_log=$(gh run view "$run_id" --log-failed 2>&1 || true)
  print_log_excerpt "$run_log"
fi
exit 1
