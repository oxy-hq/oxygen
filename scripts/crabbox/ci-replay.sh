#!/usr/bin/env bash
# Runs on the laptop. Brings a failed GitHub Actions run to a box.
#
#   ci-replay.sh <run url or id>
#       What failed: each failed job and step, the commands CI ran in the step that failed, and the error
#       lines. Reads the run with your `gh` login; nothing goes to a box.
#
#   ci-replay.sh <run url or id> <slug> -- <command>
#       Runs <command> on the box <slug> and says whether the failure reproduced. Lease the box first with
#       up.sh, from a checkout of the commit that failed: the box gets your working tree, not the run's.
#       Run cargo through cargo.sh, as everywhere on a box:
#         ci-replay.sh <run> alice-fix -- scripts/crabbox/cargo.sh clippy --workspace --all-targets
#
# The second form is Crabbox's `capsule`: it records the run, the failed job and step, the tail of the
# failed log and your command in .crabbox/capsules/run-<id>/ (gitignored), runs the command with
# `crabbox run`, and adds the outcome to that record. A command that exits 0 means the failure did NOT
# reproduce, and capsule reports that as a failed replay on purpose.
set -euo pipefail

repo=${CRABBOX_CI_REPO:-oxy-hq/oxygen-internal}
usage() {
  sed -n '2,13p' "$0" | sed 's/^# \{0,1\}//' >&2
  exit 2
}
[ $# -ge 1 ] || usage
run_id=${1##*/runs/}
run_id=${run_id%%/*}
[[ $run_id =~ ^[0-9]+$ ]] || { echo "Not a run url or id: $1" >&2; exit 2; }
shift
run_url="https://github.com/$repo/actions/runs/$run_id"
root=$(git rev-parse --show-toplevel)

if [ $# -eq 0 ]; then
  dir=$root/.crabbox/ci/run-$run_id
  mkdir -p "$dir"
  head_sha=$(gh run view "$run_id" --repo "$repo" --json headSha --jq .headSha)
  gh run view "$run_id" --repo "$repo" --json headBranch,conclusion,jobs --jq '
    "run '"$run_id"' on \(.headBranch): \(.conclusion)",
    (.jobs[] | select(.conclusion == "failure")
      | "  failed job: \(.name)   step: \([.steps[] | select(.conclusion == "failure") | .name] | join("; "))")'
  # Colour codes and the timestamp go; the job name stays in front of every line. gh prints the escape
  # character of a colour code as the two characters ^[ when it is not writing to a terminal.
  gh run view "$run_id" --repo "$repo" --log-failed |
    sed -E $'s/(\x1b|\\^\\[)\\[[0-9;]*[A-Za-z]//g' |
    awk -F'\t' '{ line = $3; sub(/^[0-9T:.Z-]+ /, "", line); print $1 "\t" line }' >"$dir/failed.log"
  [ -s "$dir/failed.log" ] || { echo "The run has no failed-step log (did it fail, and has it finished?)." >&2; exit 1; }
  echo
  # Per job: the last `Run` block before the first error is the script of the step that failed. The
  # block's first line repeats on the line after it, so the header's copy is dropped; comment lines and
  # blank lines of the script are left out.
  awk -F'\t' '
    function flush(job) {
      if (job == "" || done[job]) return
      done[job] = 1
      print "== " job
      print "   CI ran:"
      for (i = 1; i <= n; i++) print "     " block[i]
      if (n == 0) print "     " header
      if (more) print "     ... (" more " more lines; see the workflow)"
      print "   errors:"
    }
    {
      job = $1; text = $2
      if (job != cur) { cur = job; n = 0; ingroup = 0; shown = 0 }
      if (text ~ /^##\[group\]Run /) { n = 0; more = 0; ingroup = 1; sub(/^##\[group\]Run /, "", text); header = text; next }
      if (ingroup && (text ~ /^##\[endgroup\]/ || text ~ /^shell: /)) { ingroup = 0; next }
      if (ingroup) {
        if (text ~ /^[[:space:]]*(#|$)/) next
        if (n < 14) block[++n] = text; else more++
        next
      }
      if (text ~ /^##\[error\]/ || text ~ /^error(\[E[0-9]+\])?:/ || text ~ /panicked at|^test result: FAILED|^FAIL /) {
        flush(job)
        if (shown < 12 && !seen[job SUBSEP text]++) { print "     " text; shown++ }
      }
    }' "$dir/failed.log"
  echo
  echo "Full failed-step log: ${dir#"$root"/}/failed.log"
  here=$(git rev-parse HEAD)
  if [ "$here" != "$head_sha" ]; then
    echo "NOTE: the run was on commit ${head_sha:0:9}; this checkout is at ${here:0:9}. A box gets this checkout's tree."
  fi
  echo "Replay on a box:  scripts/crabbox/ci-replay.sh $run_id <slug> -- scripts/crabbox/cargo.sh <the cargo arguments above>"
  exit 0
fi

slug=$1
shift
[ "${1:-}" = -- ] && [ $# -ge 2 ] || usage
shift
command=$*
[ -n "${AWS_PROFILE:-}" ] || { echo "AWS_PROFILE is not set. Run: export AWS_PROFILE=oxy-playground" >&2; exit 1; }

capsule=$root/.crabbox/capsules/run-$run_id
rm -rf "$capsule"
crabbox capsule from-actions "$run_url" --replay "$command" --output "$capsule"
rc=0
crabbox capsule replay "$capsule" --id "$slug" || rc=$?
echo
crabbox capsule inspect "$capsule" | grep -E '^(replay|last|latest|outcome)' || true
if [ "$rc" = 0 ]; then
  echo "REPRODUCED on $slug: the command failed there as it did in CI."
else
  echo "NOT REPRODUCED as recorded (capsule exit $rc): the command passed on the box, failed in another way,"
  echo "or could not run. The lines above say which. A command that passes after your fix ends here too."
fi
echo "Record: ${capsule#"$root"/}/capsule.yaml"
exit "$rc"
