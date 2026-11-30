#!/usr/bin/env bash
# Start Postgres and the backend (detached), wait until ready, seed demo data.
# Run from the repo root on the box after build-app.sh. No credentials.
set -euo pipefail

OXY=$PWD/target/debug/oxy
[ -x "$OXY" ] || { echo "missing $OXY; run build-app.sh first" >&2; exit 1; }
phase() { echo "==> $1 (elapsed ${SECONDS}s)"; }

# --- Postgres 18 on 127.0.0.1:15432 (same container as crates/core/src/database/docker.rs) ---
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
# Leave OXY_DEV_LOGIN_EMAILS UNSET unless the caller set it: set-but-empty turns dev sign-in off,
# while unset falls back to OXY_GLOBAL_ADMINS for loopback requests (.env.example, DEVELOPMENT.md).
if [ -n "${OXY_DEV_LOGIN_EMAILS:-}" ]; then export OXY_DEV_LOGIN_EMAILS; else unset OXY_DEV_LOGIN_EMAILS; fi
# Not set: LLM keys (chat runs fail without them); OXY_ENCRYPTION_KEY (generated under ~/.local/share/oxy).

# --- Backend, fully detached so it survives the SSH session ---
phase "backend"
mkdir -p .oxy-dev/logs
if [ -f .oxy-dev/backend.pid ] && kill -0 "$(cat .oxy-dev/backend.pid)" 2>/dev/null; then
  echo "backend already running (pid $(cat .oxy-dev/backend.pid))"
else
  setsid nohup "$OXY" serve --enterprise --host 127.0.0.1 --port 3000 \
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

echo "On the laptop run: crabbox tunnel --id <slug> --local-port 3000 3000"
echo "then open: http://127.0.0.1:3000/dev-login?as=staff"
