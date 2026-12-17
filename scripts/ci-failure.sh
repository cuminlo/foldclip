#!/usr/bin/env bash
# Wait for the latest CI run of the current branch's HEAD and print concise
# failure excerpts (plus check-run annotations when a job fails before running steps).
# Usage: scripts/ci-failure.sh [run-id]
set -euo pipefail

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

# Retry transient `gh run watch` disconnects (e.g. API EOF) while the run is not completed.
for attempt in 1 2 3 4 5; do
  gh run watch "$run_id" --exit-status >/dev/null 2>&1 || true
  run_status=$(gh run view "$run_id" --json status --jq .status 2>/dev/null || echo "")
  if [ "$run_status" = "completed" ]; then
    break
  fi
  if [ "$attempt" -lt 5 ]; then
    sleep 5
  fi
done

conclusion=$(gh run view "$run_id" --json conclusion --jq .conclusion)

if [ "$conclusion" = "success" ]; then
  echo "CI run $run_id: success"
  gh run view "$run_id" --json jobs --jq '.jobs[] | "  [\(.conclusion)] \(.name)"'
  exit 0
fi

echo "CI run $run_id: $conclusion"
gh run view "$run_id" --json jobs --jq '.jobs[] | "  [\(.conclusion)] \(.name)"'

repo=$(gh repo view --json nameWithOwner --jq .nameWithOwner 2>/dev/null || true)
if [ -n "$repo" ]; then
  failed_job_ids=$(gh run view "$run_id" --json jobs \
    --jq '.jobs[] | select(.conclusion != "success" and .conclusion != "skipped" and .conclusion != null) | .databaseId' || true)
  if [ -n "$failed_job_ids" ]; then
    while IFS= read -r job_id; do
      [ -z "$job_id" ] && continue
      job_name=$(gh run view "$run_id" --json jobs \
        --jq ".jobs[] | select(.databaseId == $job_id) | .name" 2>/dev/null || echo "job $job_id")
      annotations=$(gh api "repos/${repo}/check-runs/${job_id}/annotations" \
        --jq '.[] | "  [\(.annotation_level)] \(.message)"' 2>/dev/null || true)
      if [ -n "$annotations" ]; then
        echo "Annotations for ${job_name}:"
        printf '%s\n' "$annotations"
      fi
    done <<< "$failed_job_ids"
  fi
fi

log=$(gh run view "$run_id" --log-failed 2>&1 \
  | perl -pe 's/\e\[[0-9;]*m//g; s/\^\[\[[0-9;]*m//g; s/^\xEF\xBB\xBF//; s/^[^\t]*\t[^\t]*\t//; s/^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9:.]+Z //' || true)
if [ -n "$log" ]; then
  excerpt=$(printf '%s\n' "$log" | grep -E -A12 '^error|error\[|panicked|FAILED' | head -120 || true)
  if [ -n "$excerpt" ]; then
    printf '%s\n' "$excerpt"
  else
    printf '%s\n' "$log" | tail -60
  fi
fi
exit 1
