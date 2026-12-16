#!/usr/bin/env bash
# Copy to the clipboard the variables a Claude Code cloud environment needs for Crabbox, so cloud
# sessions started from claude.ai/code or the Claude app can lease boxes (cloud-session.sh).
# Run once on a laptop that is signed in to AWS (oxy-playground) and to the Crabbox coordinator,
# then paste into claude.ai/code, your environment's settings, "Environment variables".
#
#   AWS_PROFILE=oxy-playground scripts/crabbox/cloud-env.sh
#
# Nothing is printed: the values are secrets, and the terminal's scrollback (or an agent's
# transcript, if an agent runs this) is no place for them. Without pbcopy they go to a file only
# you can read, and the path is printed.
#
# What you paste, and whose it is:
#   CRABBOX_AWS_ACCESS_KEY_ID, CRABBOX_AWS_SECRET_ACCESS_KEY   shared: the crabbox-cloud-agent key
#   CRABBOX_AGENT_TS_KEY                                       shared: the tag:agent Headscale key
#   CRABBOX_COORDINATOR, CRABBOX_COORDINATOR_TOKEN             yours: your coordinator sign-in
#   CRABBOX_OWNER                                              yours: your git email, tags your boxes
# Use your own environment, not one shared with others: it holds your coordinator token, and
# anyone who can use an environment can read its variables.
set -euo pipefail
cd "$(dirname "$0")/../.."

[ -n "${AWS_PROFILE:-}" ] || { echo "AWS_PROFILE is not set. Run: export AWS_PROFILE=oxy-playground" >&2; exit 1; }

param() {
  aws ssm get-parameter --region us-west-2 --with-decryption --name "$1" --query Parameter.Value --output text
}

cfg=$(crabbox config path)
token=$(awk '/^broker:/ {b=1; next} /^[^ ]/ {b=0} b && $1 == "token:" {print $2; exit}' "$cfg")
url=$(awk '/^broker:/ {b=1; next} /^[^ ]/ {b=0} b && $1 == "url:" {print $2; exit}' "$cfg")
[ -n "$token" ] && [ -n "$url" ] || {
  echo "This laptop is not signed in to the Crabbox coordinator: run scripts/crabbox/coordinator-login.sh first." >&2
  exit 1
}

key=$(param /oxy-playground/crabbox/agent-access-key)
tskey=$(param /oxy-playground/tailscale/agent-authkey)
case $tskey in set-by-hand | "") echo "The tag:agent Headscale key was never stored (internal-docs/crabbox-control-plane.md, section 8)." >&2; exit 1 ;; esac

block=$(KEY="$key" TSKEY="$tskey" URL="$url" TOKEN="$token" OWNER="$(git config user.email)" python3 -c '
import json, os
e = os.environ
k = json.loads(e["KEY"])
for name, value in [
    ("CRABBOX_AWS_ACCESS_KEY_ID", k["id"]),
    ("CRABBOX_AWS_SECRET_ACCESS_KEY", k["secret"]),
    ("CRABBOX_AGENT_TS_KEY", e["TSKEY"]),
    ("CRABBOX_COORDINATOR", e["URL"]),
    ("CRABBOX_COORDINATOR_TOKEN", e["TOKEN"]),
    ("CRABBOX_OWNER", e["OWNER"]),
]:
    print(name + "=" + value)
')

if command -v pbcopy >/dev/null 2>&1; then
  printf '%s\n' "$block" | pbcopy
  echo "Copied 6 variables to the clipboard. Paste them into claude.ai/code, your environment's settings, \"Environment variables\"."
else
  out=$(mktemp "${TMPDIR:-/tmp}/crabbox-cloud-env.XXXXXX")
  chmod 600 "$out"
  printf '%s\n' "$block" >"$out"
  echo "Wrote 6 variables to $out (readable by you only). Paste them into your environment's settings, then delete the file."
fi
