#!/usr/bin/env bash
# Write the brief the hermit queue's agent works from, to stdout.
#
#   scripts/hermit/brief.sh <issue number> <branch>
#
# The issue with its comments, and, when a pull request is already open from
# <branch>, that pull request's reviews, review comments and failed checks. The
# agent's job has no token that can read any of this, so it is collected here
# (.github/workflows/hermit.yaml, job `pick`). Needs GH_TOKEN and GH_REPO.
set -euo pipefail

issue=$1
branch=$2

# The queue's own progress comments are noise to the next round.
own='select(.author.login != "github-actions" and .author.login != "github-actions[bot]")'

gh issue view "$issue" --json number,title,body,author,url,comments --jq '
  "# Issue #\(.number): \(.title)\n\n\(.url)\nFiled by \(.author.login)\n\n\(.body // "")\n",
  (.comments[] | '"$own"' | "## Comment by \(.author.login), \(.createdAt)\n\n\(.body)\n")'

pr=$(gh pr list --head "$branch" --state open --json number --jq '.[0].number // ""')
[ -n "$pr" ] || exit 0

echo "# Pull request #$pr is already open for this issue, from \`$branch\`"
echo
echo "You are on that branch. Address what follows; the newest entries matter most."
echo
gh pr view "$pr" --json reviews,comments --jq '
  (.reviews[] | select((.body // "") != "") | "## Review by \(.author.login) (\(.state)), \(.submittedAt)\n\n\(.body)\n"),
  (.comments[] | '"$own"' | "## Comment by \(.author.login), \(.createdAt)\n\n\(.body)\n")'
gh api --paginate "repos/$GH_REPO/pulls/$pr/comments" --jq '
  .[] | "## Review comment by \(.user.login) on \(.path):\(.line // .original_line // "?")\n\n\(.body)\n"'

echo "## Checks that failed on the last push"
echo
gh pr checks "$pr" --json name,state,link \
  --jq '[.[] | select(.state == "FAILURE")] | if length == 0 then "None." else .[] | "- \(.name): \(.link)" end' \
  || true   # gh exits non-zero whenever a check failed or is still running
