#!/usr/bin/env bash
# Turns the result of the Redump check into one GitHub issue: opened when something
# changed, updated when the changes differ, closed once the check passes again.
# Usage: redump-check-issue.sh <dir with status and report.md>   (needs gh, GH_TOKEN)
set -euo pipefail

dir=$1
label=redump-check

if [ ! -f "$dir/status" ]; then
  echo "::error::The check did not finish, so Redump was not checked. See the step above."
  exit 1
fi
status=$(cat "$dir/status")
issue=$(gh issue list --label "$label" --state open --limit 1 --json number --jq '.[0].number // empty')

case "$status" in
  ok)
    if [ -n "$issue" ]; then
      gh issue close "$issue" --comment "The check passes again: $RUN_URL"
    fi
    ;;
  changed)
    {
      echo "The nightly check found that redump.info no longer matches what the app was built for."
      echo
      cat "$dir/report.md"
      echo "Once the app handles this, update \`KNOWN_SECTIONS\` in \`src-tauri/src/redump_check.rs\` and"
      echo "\`src/shared/redumpSystems.json\` (\`scripts/parse-redump-systems.mjs\`). This issue closes itself when the check passes."
    } > "$dir/issue.md"
    if [ -z "$issue" ]; then
      gh label create "$label" --description "Redump changed or broke" --color D93F0B --force
      gh issue create --title "Redump changed: the app may need an update" --label "$label" --body-file "$dir/issue.md"
    elif [ "$(gh issue view "$issue" --json body --jq .body | tr -d '\r')" != "$(cat "$dir/issue.md")" ]; then
      gh issue edit "$issue" --body-file "$dir/issue.md"
      gh issue comment "$issue" --body "The changes are different now; the description is updated. $RUN_URL"
    fi
    ;;
  *)
    echo "::error::redump.info could not be checked, even after retrying. This is usually a brief outage."
    cat "$dir/report.md"
    exit 1
    ;;
esac
