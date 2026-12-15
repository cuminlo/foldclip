#!/usr/bin/env bash
# Wait for the latest CI run of the current branch's HEAD and print concise
# failure excerpts. Usage: scripts/ci-failure.sh [run-id]
set -euo pipefail

if [ "$#" -ge 1 ]; then
  run_id="$1"
else
  branch=$(git rev-parse --abbrev-ref HEAD)
  head_sha=$(git rev-parse HEAD)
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
    echo "No CI run found for ${branch} @ ${head_sha:0:7}. Push first." >&2
    exit 2
  fi
fi

gh run watch "$run_id" --exit-status >/dev/null 2>&1 || true
conclusion=$(gh run view "$run_id" --json conclusion --jq .conclusion)

if [ "$conclusion" = "success" ]; then
  echo "CI run $run_id: success"
  gh run view "$run_id" --json jobs --jq '.jobs[] | "  [\(.conclusion)] \(.name)"'
  exit 0
fi

echo "CI run $run_id: $conclusion"
gh run view "$run_id" --json jobs --jq '.jobs[] | "  [\(.conclusion)] \(.name)"'
log=$(gh run view "$run_id" --log-failed 2>&1 \
  | perl -pe 's/\e\[[0-9;]*m//g; s/\^\[\[[0-9;]*m//g; s/^\xEF\xBB\xBF//; s/^[^\t]*\t[^\t]*\t//; s/^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9:.]+Z //')
excerpt=$(printf '%s\n' "$log" | grep -E -A12 '^error|error\[|panicked|FAILED' | head -120 || true)
if [ -n "$excerpt" ]; then
  printf '%s\n' "$excerpt"
else
  printf '%s\n' "$log" | tail -60
fi
exit 1
