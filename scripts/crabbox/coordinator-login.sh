#!/usr/bin/env bash
# Runs on the laptop, once per laptop. Points the crabbox CLI at the team's Crabbox coordinator
# (https://crabbox.ops.oxy.tech) and signs you in with GitHub, so that each box you lease is recorded there
# under your GitHub account and the portal shows it with its load, memory and disk. up.sh needs it: ferret
# counts each person's boxes by those records, so up.sh refuses a laptop that is not signed in (lib.sh,
# require_coordinator_sign_in). See scripts/crabbox/README.md, "Set up once".
#
# Nothing else changes: this laptop still creates and deletes its boxes with its own AWS session, and
# when the coordinator cannot be reached every crabbox command prints a warning and carries on.
#
# Usage: coordinator-login.sh [--no-browser]
#        coordinator-login.sh --undo     sign out and forget the coordinator
set -euo pipefail

url=${CRABBOX_COORDINATOR_URL:-https://crabbox.ops.oxy.tech}

if [ "${1:-}" = --undo ]; then
  # `crabbox logout` removes the token and leaves the URL and the mode, and `set-broker` refuses an empty
  # URL, so no crabbox command takes the laptop back to having no coordinator. With the URL left in place
  # every command would try the coordinator without a token and print a warning. So the `broker:` block is
  # taken out of the user config file here: it and the indented lines under it, nothing else.
  cfg=$(crabbox config path)
  crabbox logout >/dev/null 2>&1 || true
  if [ -f "$cfg" ]; then
    python3 - "$cfg" <<'PY'
import sys
path = sys.argv[1]
kept, inside = [], False
for line in open(path).read().splitlines(keepends=True):
    if line.startswith("broker:"):
        inside = True
        continue
    if inside and (line.startswith((" ", "\t")) or not line.strip()):
        continue
    inside = False
    kept.append(line)
open(path, "w").write("".join(kept))
PY
  fi
  if crabbox config show 2>/dev/null | grep -q '^broker=- '; then
    echo "Signed out. This laptop no longer uses the coordinator."
  else
    echo "Could not remove the coordinator from $cfg. Remove its 'broker:' block by hand." >&2
    exit 1
  fi
  exit 0
fi

# THE ORDER MATTERS. `crabbox login` writes the mode in effect into your user config, and Crabbox's default
# mode is `managed`, in which the coordinator creates the box. Ours must not: a box it creates cannot join
# the private network in Crabbox 0.84.0, and it has no AWS
# permission to create one anyway. So the mode is set to `registered` first, and login then keeps it.
crabbox config set-broker --url "$url" --mode registered

# Opens GitHub in your browser. You must be a member of the oxy-hq organisation.
crabbox login --url "$url" "$@"

# Say what was stored, so a laptop left in `managed` mode is seen here and not at the next lease.
mode=$(crabbox config show 2>/dev/null | sed -nE 's/^broker=.* mode=([a-z]+) .*/\1/p' | head -1)
if [ "$mode" != registered ]; then
  echo "The stored mode is '${mode:-unknown}', not 'registered'. Run: crabbox config set-broker --url $url --mode registered" >&2
  exit 1
fi
crabbox whoami
echo "Signed in. Boxes you lease from now on appear at $url/portal"
