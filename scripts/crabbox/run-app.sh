#!/usr/bin/env bash
# Start Postgres and the backend (detached), wait until ready, seed demo data.
# Run from the repo root on the box after build-app.sh. No credentials.
set -euo pipefail

OXY=$PWD/target/debug/oxy
[ -x "$OXY" ] || { echo "missing $OXY; run build-app.sh first" >&2; exit 1; }
phase() { echo "==> $1 (elapsed ${SECONDS}s)"; }

# --- Postgres 18 on 127.0.0.1:15432 (same container as crates/composition/commands/src/docker.rs) ---
# `sudo docker`: the docker group is not active in the current SSH session.
phase "postgres"
if ! sudo docker ps --format '{{.Names}}' | grep -qx oxy-postgres; then
  sudo docker rm -f oxy-postgres >/dev/null 2>&1 || true
  sudo docker run -d --name oxy-postgres --restart unless-stopped \
    -e POSTGRES_USER=postgres -e POSTGRES_PASSWORD=postgres -e POSTGRES_DB=oxy \
    -v oxy-postgres-data:/var/lib/postgresql -p 127.0.0.1:15432:5432 postgres:18-alpine
fi
until sudo docker exec oxy-postgres pg_isready -U postgres -d oxy >/dev/null 2>&1; do sleep 1; done
echo "postgres ready after ${SECONDS}s"

# --- Env: same variables scripts/dev-up.sh backend_env() sets ---
export OXY_DATABASE_URL=postgresql://postgres:postgres@127.0.0.1:15432/oxy
export MAGIC_LINK_LOCAL_TEST=true
export OXY_APP_EMAIL_LOCAL_TEST=1
export OXY_OLTP_PROVIDER=local
export OXY_OLTP_ADMIN_URL=$OXY_DATABASE_URL
export OXY_GLOBAL_ADMINS=${OXY_GLOBAL_ADMINS:-you@oxy.tech}
# Dev sign-in must work for requests that do not come from loopback (the private URL below). The server
# only serves the list it infers from OXY_GLOBAL_ADMINS to loopback callers; a list typed in
# OXY_DEV_LOGIN_EMAILS is served to any caller. So name the list here: the global admins (what
# ?as=staff signs in as) plus the seeded personas ?as=owner, member, operator and partner sign in as.
# Anyone who can reach port 3000 can sign in as any of these, with no password. That is people signed in
# to the company's private network (its policy admits members to tag:crabbox on 22, 2222 and 3000, and the
# box's security group admits no one on 3000 from the internet), and what they get is the box's demo data. A caller-set OXY_DEV_LOGIN_EMAILS wins; set-but-empty is treated as unset.
if [ -z "${OXY_DEV_LOGIN_EMAILS:-}" ]; then
  OXY_DEV_LOGIN_EMAILS="$OXY_GLOBAL_ADMINS,maya.nguyen@acme.test,amara.larsson@acme.test,app-operator@oxy.local,oliver.okafor@acme.test"
fi
export OXY_DEV_LOGIN_EMAILS
# Not set: LLM keys (chat runs fail without them); OXY_ENCRYPTION_KEY (generated under ~/.local/share/oxy).

# --- Backend, fully detached so it survives the SSH session ---
phase "backend"
mkdir -p .oxy-dev/logs
if [ -f .oxy-dev/backend.pid ] && kill -0 "$(cat .oxy-dev/backend.pid)" 2>/dev/null; then
  echo "backend already running (pid $(cat .oxy-dev/backend.pid))"
else
  setsid nohup "$OXY" serve --enterprise --host 0.0.0.0 --port 3000 \
    --internal-host 127.0.0.1 --internal-port 3001 \
    </dev/null >.oxy-dev/logs/backend.log 2>&1 &
  echo $! > .oxy-dev/backend.pid
fi

ready=0
for _ in $(seq 1 120); do
  if curl -sf --max-time 3 http://127.0.0.1:3000/api/ready >/dev/null; then ready=1; break; fi
  sleep 2
done
if [ "$ready" != 1 ]; then
  echo "backend not ready after 240s; last 40 log lines:" >&2
  tail -n 40 .oxy-dev/logs/backend.log >&2
  exit 1
fi
echo "backend ready after ${SECONDS}s"

# --- Seed demo org/workspace (idempotent) ---
phase "seed"
"$OXY" dev seed --workspace-path ./examples
echo "seed done after ${SECONDS}s"

# The box's address on the company's private network: it joined Headscale when it was leased
# (.crabbox.yaml, `tailscale:`). MagicDNS gives it a name, crabbox-<slug>.tailnet.oxy.tech.
# Crabbox records both under /var/lib/crabbox when the box joins; the tailscale CLI is the fallback.
ts_ip=$(cat /var/lib/crabbox/tailscale-ipv4 2>/dev/null || tailscale ip -4 2>/dev/null | head -1 || true)
ts_name=$(cat /var/lib/crabbox/tailscale-fqdn 2>/dev/null || true)
ts_name=${ts_name%.}

echo
echo "Two ways to open the app:"
echo "1. Tunnel (always works). On the laptop run: crabbox tunnel --id <slug> --local-port 3000 3000"
echo "   then open: http://127.0.0.1:3000/dev-login?as=staff"
if [ -n "$ts_ip" ]; then
  echo "2. Private URL: http://${ts_name:-$ts_ip}:3000/dev-login?as=staff  (or http://$ts_ip:3000)"
  echo "   Needs the laptop to be on the company's private network (Tailscale joined to headscale.ops.oxy.tech)."
  if ! curl -sf --max-time 3 "http://$ts_ip:3000/api/ready" >/dev/null; then
    echo "   (the app does not answer on $ts_ip:3000: if it was started by an older run-app.sh it listens" >&2
    echo "   on loopback only; run stop-app.sh, then run-app.sh again)" >&2
  fi
else
  echo "2. No private URL: this box is not on the private network (leased before 2026-12-02?). Use the tunnel."
fi
