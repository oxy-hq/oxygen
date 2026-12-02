#!/usr/bin/env bash
# apt-get install that survives a mirror mid-sync, and fails loudly when it
# cannot.
#
#   apt-install.sh --require <tool>[,<tool>...] <package>...
#
# Why: `apt-get update` against a mirror that is mid-sync prints
# "E: Failed to fetch ... File has unexpected size ... Mirror sync in
# progress?" and "E: Some index files failed to download. They have been
# ignored", and can still exit 0. The install then cannot locate the package,
# and the job dies later on `protoc: command not found` (exit 127), which
# reads as anything but a mirror problem. Seen 2026-12-02 on the arm64 fleet,
# job 143236119895. `-o Acquire::Retries` alone does not help: it retries a
# failed fetch at once, and a mirror mid-sync is still mid-sync.
#
# So: any `E:` line counts as failure whatever the exit code, each apt command
# is retried with a backoff, and every required tool is asserted on PATH at the
# end, naming the one that is missing.
set -euo pipefail

require=""
if [[ "${1:-}" == "--require" ]]; then
  require="${2:?--require needs a comma-separated tool list}"
  shift 2
fi
if [[ $# -eq 0 ]]; then
  echo "::error::apt-install.sh: no packages given" >&2
  exit 2
fi

attempts=3
log="$(mktemp)"
trap 'rm -f "$log"' EXIT

# Run one apt-get command; fail on a non-zero exit OR any `E:` line.
apt_ok() {
  local rc=0
  sudo apt-get -o Acquire::Retries=3 "$@" 2>&1 | tee "$log" || rc=$?
  if [[ $rc -ne 0 ]]; then
    return "$rc"
  fi
  if grep -q '^E:' "$log"; then
    return 1
  fi
}

# Retry `apt_ok <args>` up to $attempts times, sleeping 10s, then 20s.
apt_retry() {
  local n
  for ((n = 1; n <= attempts; n++)); do
    if apt_ok "$@"; then
      return 0
    fi
    if ((n < attempts)); then
      echo "::warning::apt-get $1 failed (attempt $n/$attempts); retrying in $((n * 10))s"
      sleep $((n * 10))
    fi
  done
  echo "::error::apt-get $1 failed $attempts times; an apt mirror failure (mirror sync in progress?), not a code problem. Re-run the job."
  return 1
}

# Try the runner image's own index first: `apt-get update` costs 3-5s per job
# and is only needed when that index is too stale to resolve the packages.
if ! apt_ok install -y "$@"; then
  apt_retry update
  apt_retry install -y "$@"
fi

missing=()
IFS=',' read -r -a tools <<<"$require"
for tool in "${tools[@]}"; do
  [[ -n "$tool" ]] || continue
  command -v "$tool" >/dev/null || missing+=("$tool")
done
if [[ ${#missing[@]} -gt 0 ]]; then
  echo "::error::${missing[*]} not on PATH after apt-get install $*; an apt or mirror failure, not a code problem. Re-run the job."
  exit 1
fi
