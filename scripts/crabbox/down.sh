#!/usr/bin/env bash
# Runs on the laptop. Stop the box and clean up leftover leases. Usage: down.sh <slug>
# `crabbox cleanup` covers the whole account but skips running boxes, so another
# agent's live box is left alone (checked 2026-11-30 with --dry-run).
set -euo pipefail
usage="usage: down.sh <slug>"
case "${1:-}" in
  -h | --help) echo "$usage"; exit 0 ;;
  -*) echo "$usage" >&2; exit 2 ;;
esac
slug=${1:?$usage}
[ -n "${AWS_PROFILE:-}" ] || { echo "AWS_PROFILE is not set. Run: export AWS_PROFILE=oxy-playground" >&2; exit 1; }
crabbox stop --provider aws --id "$slug"
crabbox cleanup --provider aws
