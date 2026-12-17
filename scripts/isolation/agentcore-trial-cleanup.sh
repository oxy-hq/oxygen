#!/usr/bin/env bash
# Deletes every resource the AgentCore isolation trial created (account 575455576647,
# oxy-dev, us-west-2). Safe to re-run. Lists first; pass --yes to delete.
set -euo pipefail
export AWS_PROFILE="${AWS_PROFILE:-oxy-dev}" AWS_REGION="${AWS_REGION:-us-west-2}"
[ "$(aws sts get-caller-identity --query Account --output text)" = "575455576647" ] || { echo "not oxy-dev" >&2; exit 1; }
ids=$(aws bedrock-agentcore-control list-code-interpreters \
  --query "codeInterpreterSummaries[?starts_with(name, 'oxy_isolation_trial_')].codeInterpreterId" --output text)
for id in $ids; do
  echo "code interpreter: $id"
  [ "${1:-}" = "--yes" ] && aws bedrock-agentcore-control delete-code-interpreter --code-interpreter-id "$id"
done
[ "${1:-}" = "--yes" ] || echo "dry run: re-run with --yes to delete"
