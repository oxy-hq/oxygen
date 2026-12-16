#!/usr/bin/env bash
# Start Postgres (with OXY_BOX_AIRHOUSE=1, the local Airhouse too) and the backend (detached), wait until ready,
# seed demo data.
# Run from the repo root on the box after build-app.sh. No credentials: the Airhouse images are public
# on ghcr.io (an anonymous pull), and nothing here logs in to a registry.
set -euo pipefail

OXY=$PWD/target/debug/oxy
[ -x "$OXY" ] || { echo "missing $OXY; run build-app.sh first" >&2; exit 1; }
phase() { echo "==> $1 (elapsed ${SECONDS}s)"; }

# --- Postgres 18 on :15432 and the local Airhouse (:8080 admin, :5445 wire) ---
# With OXY_BOX_AIRHOUSE=1, `oxy start --db-only` starts both, as `just up` does (scripts/dev-up.sh). It runs under sudo: the docker
# group is not active in the current SSH session. It recreates the containers, so it runs only when the
# backend is not already up; the data volumes survive. The images are public (anonymous pull, no login).
phase "postgres and airhouse"
backend_up=0
if [ -f .oxy-dev/backend.pid ] && kill -0 "$(cat .oxy-dev/backend.pid)" 2>/dev/null; then backend_up=1; fi
airhouse_ok() { curl -sf --max-time 3 http://127.0.0.1:8080/healthz >/dev/null 2>&1; }
pg_ok() { sudo docker exec oxy-postgres pg_isready -U postgres -d oxy >/dev/null 2>&1; }
if [ "${OXY_BOX_AIRHOUSE:-0}" != 1 ]; then
  # The default: Postgres only, no Airhouse (the SQL client and the pages that read the demo data stay empty).
  # The Airhouse adds 47 to 80 s to a new box, mostly the seed loading demo data into it, so it is opt-in:
  # OXY_BOX_AIRHOUSE=1 (README, "What a box shows").
  if ! sudo docker ps --format '{{.Names}}' | grep -qx oxy-postgres; then
    sudo docker rm -f oxy-postgres >/dev/null 2>&1 || true
    sudo docker run -d --name oxy-postgres --restart unless-stopped \
      -e POSTGRES_USER=postgres -e POSTGRES_PASSWORD=postgres -e POSTGRES_DB=oxy \
      -v oxy-postgres-data:/var/lib/postgresql -p 127.0.0.1:15432:5432 postgres:18-alpine
  fi
elif pg_ok && airhouse_ok; then
  echo "postgres and airhouse already running"
elif [ "$backend_up" = 1 ]; then
  echo "NOTE: the backend is running without Airhouse; run stop-app.sh, then run-app.sh, to start it" >&2
else
  scripts/crabbox/prefetch-images.sh wait 240 || true
  start=$SECONDS
  # A failed Airhouse pull or start must not fail the lease: fall back to Postgres alone (the SQL client
  # and the demo-data pages stay empty; run stop-app.sh and run-app.sh again to retry the pull).
  if ! sudo "$OXY" start --db-only; then
    echo "NOTE: the Airhouse did not start; going on with Postgres only" >&2
    sudo "$OXY" start --db-only --no-airhouse
  fi
  echo "postgres and airhouse started in $((SECONDS - start))s"
fi
until pg_ok; do sleep 1; done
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
# The local Airhouse `oxy start --db-only` started, the same values scripts/dev-up.sh gives the backend
# (the admin token is the local compose file's, not a secret). Unset when the escape hatch skipped it.
if airhouse_ok; then
  export AIRHOUSE_BASE_URL=http://localhost:8080 AIRHOUSE_ADMIN_TOKEN=airhouse-local-token
  export AIRHOUSE_WIRE_HOST=localhost AIRHOUSE_WIRE_PORT=5445
fi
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
"$OXY" dev seed --workspace-path ./examples --fixtures
echo "seed done after ${SECONDS}s"

# Which demo pages have rows and which are empty on purpose. A failure is a NOTE, not a failed lease:
# the box is still usable, but a surface the seed fills is empty.
phase "seed check"
"$OXY" dev seed --check || echo "NOTE: a surface the seed fills is empty (EMPTY above); the box is up but that page will look blank" >&2

# The box's address on the company's private network: it joined Headscale when it was leased
# (.crabbox.yaml, `tailscale:`). Crabbox records it under /var/lib/crabbox when the box joins; the
# tailscale CLI is the fallback. The URL uses the address, not the MagicDNS name
# crabbox-<slug>.tailnet.oxy.tech: oxy.tech sends HSTS with includeSubDomains, so a browser that has
# been to oxy.tech forces the name onto HTTPS and fails (ERR_SSL_PROTOCOL_ERROR, 2026-12-16).
ts_ip=$(cat /var/lib/crabbox/tailscale-ipv4 2>/dev/null || tailscale ip -4 2>/dev/null | head -1 || true)

echo
echo "Two ways to open the app:"
echo "1. Tunnel (always works). On the laptop run: crabbox tunnel --id <slug> --local-port 3000 3000"
echo "   then open: http://127.0.0.1:3000/dev-login?as=staff"
if [ -n "$ts_ip" ]; then
  echo "2. Private URL: http://$ts_ip:3000/dev-login?as=staff"
  echo "   Needs the laptop to be on the company's private network (Tailscale joined to headscale.ops.oxy.tech)."
  if ! curl -sf --max-time 3 "http://$ts_ip:3000/api/ready" >/dev/null; then
    echo "   (the app does not answer on $ts_ip:3000: if it was started by an older run-app.sh it listens" >&2
    echo "   on loopback only; run stop-app.sh, then run-app.sh again)" >&2
  fi
else
  echo "2. No private URL: this box is not on the private network (leased before 2026-12-02?). Use the tunnel."
fi
