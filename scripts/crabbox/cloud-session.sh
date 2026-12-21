#!/usr/bin/env bash
# Make a Claude Code cloud session (started from claude.ai/code or the Claude app) able to lease and
# drive Crabbox boxes as a laptop does: run this once per session, then use up.sh, rjust and crabbox
# run exactly as the README says, with AWS_PROFILE=oxy-playground.
#
#   scripts/crabbox/cloud-session.sh              # idempotent; prints what it did and the network state
#   scripts/crabbox/cloud-session.sh route <slug>  # make crabbox-<slug> reachable (up.sh and rjust do it)
#
# What a laptop has that a cloud session does not, and what this puts in its place
# (internal-docs/crabbox-control-plane.md, section 8):
#   - The private network. The session's VM leaves only through Anthropic's HTTPS proxy, and raw TCP 22
#     is blocked (probed 2026-12-15). Tailscale runs without root (userspace networking), reaches
#     Headscale and Tailscale's relays through that proxy on 443, and joins as tag:agent with an
#     ephemeral key, so the device disappears when the session ends. tag:agent may reach Crabbox boxes
#     on 22, 2222 and 3000 and nothing else (infrastructure repo, headscale policy-configmap.yaml).
#     A userspace Tailscale gives the VM no route to 100.x and no MagicDNS. Crabbox resolves
#     crabbox-<slug> itself and dials it directly while a box boots (0.85.1, ssh.go, the bootstrap
#     wait), so `route <slug>` gives each box a loopback address in /etc/hosts and forwards its ports
#     22, 2222 and 3000 there through `tailscale nc`. up.sh and rjust run it for their slug (lib.sh,
#     cloud_route_box). ssh to a bare 100.x address goes through `tailscale nc` (a ProxyCommand in
#     ~/.ssh/config, which Crabbox's own SSH config includes).
#   - The AWS SSO session. The environment holds the access key of the IAM user crabbox-cloud-agent
#     (infrastructure repo, oxy-playground/crabbox-cloud-agent.tf): it can create only what is tagged
#     crabbox=true, change or delete only what already is, and read the build cache and the boxes'
#     join key. Written here as the profile oxy-playground, so the scripts run unchanged.
#   - The coordinator sign-in. CRABBOX_COORDINATOR_TOKEN is the person's own token, so the boxes are
#     recorded under that person (lib.sh, require_coordinator_sign_in).
#
# The cloud environment's variables (claude.ai/code, the environment's settings), printed by
# scripts/crabbox/cloud-env.sh on a laptop signed in to AWS and the coordinator:
#   CRABBOX_AWS_ACCESS_KEY_ID, CRABBOX_AWS_SECRET_ACCESS_KEY   the crabbox-cloud-agent key
#   CRABBOX_AGENT_TS_KEY                                       the tag:agent Headscale key
#   CRABBOX_COORDINATOR, CRABBOX_COORDINATOR_TOKEN             the person's coordinator sign-in
#   CRABBOX_OWNER                                              the person's email: tags the boxes
# Network access: Full, or Limited with headscale.ops.oxy.tech, crabbox.ops.oxy.tech,
# *.tailscale.com and the AWS endpoints added.
#
# It refuses to run anywhere but a cloud session (CLAUDE_CODE_REMOTE=true): on a laptop it would
# replace the person's own AWS profile and SSH config. CRABBOX_CLOUD_SESSION_FORCE=1 overrides that,
# for testing in a throwaway container.
set -euo pipefail

# Versions installed here; the laptop's are whatever Homebrew has. Each comes with the sha256 of its
# download, pinned here and not read from the server that serves the file, so a replaced release fails
# the check instead of passing it. A bump changes the version and its hashes in one commit. Where they
# came from (2026-12-16): crabbox's release checksums.txt, tailscale's .sha256 files, and for the AWS
# CLI the zips themselves after their .sig verified against the AWS CLI Team key
# (FB5DB77FD5C118B80511ADA8A6310ACC4672475C, published in the AWS CLI install guide).
CRABBOX_VERSION=0.85.1
TAILSCALE_VERSION=1.106.6
AWSCLI_VERSION=2.44.1
# shellcheck disable=SC2034  # read by name, in pinned()
declare -r \
  CRABBOX_SHA256_amd64=75f1b07c6813518b70ffbe3d2098a7151dad05b54fffecdfd997a4a30b635ff1 \
  CRABBOX_SHA256_arm64=88af9a72b48b0ae626fe0b34a339bc3e1438644629efcd0a6c5993fa9f708474 \
  TAILSCALE_SHA256_amd64=c5913f5e0ffe507759df6bdc318c6668b808dd798dd48ccdb085403c3b702eb7 \
  TAILSCALE_SHA256_arm64=76acc25127c51ea02241030e996e986144d8b9e1097140bba84bd37853ed0c28 \
  AWSCLI_SHA256_amd64=d0117b7eb21882a67ff52e43dcf0a3c8f15153a1142a8b9756219501ec9be702 \
  AWSCLI_SHA256_arm64=a2ab353d6ce5db0eb89d5d79f01da5858f049074d9a8a79ebf0c6e070832c20c

CONTROL_URL=${CRABBOX_CONTROL_URL:-https://headscale.ops.oxy.tech}
STATE=$HOME/.local/state/crabbox-cloud
SOCKET=$STATE/tailscaled.sock
BIN=/usr/local/bin

say() { printf 'cloud-session: %s\n' "$*"; }
die() { printf 'cloud-session: %s\n' "$*" >&2; exit 1; }

if [ "${CLAUDE_CODE_REMOTE:-}" != true ] && [ "${CRABBOX_CLOUD_SESSION_FORCE:-}" != 1 ]; then
  die "this is for a Claude Code cloud session only; on a laptop use scripts/crabbox/README.md, \"Set up once\"."
fi

# route <slug>: crabbox-<slug> and its tailnet name resolve to a loopback address of their own, on
# which ports 22, 2222 and 3000 are forwarded to the box through the userspace tailscaled. The address
# comes from the slug, so a second call, or another session's call, picks the same one. Forwarders are
# started only once per port: a pid file per forwarder says whether it still runs.
route_box() {
  local slug=$1 name h ip port pidfile
  case $slug in '' | *[!a-z0-9-]*) die "route: not a slug: '$slug'" ;; esac
  name=crabbox-$slug
  h=$(printf '%s' "$slug" | sha256sum | cut -c1-4)
  ip=127.77.$((16#${h:0:2} % 254 + 1)).$((16#${h:2:2} % 254 + 1))
  if ! grep -qE "[[:space:]]$name([[:space:]]|\$)" /etc/hosts; then
    # Appended, never rewritten: /etc/hosts can be a bind mount, which sed -i cannot replace. The
    # FQDN twice, the second with the trailing dot Crabbox uses once the box is up ("ready
    # ssh=crabbox@crabbox-<slug>.tailnet.oxy.tech.:2222"), which glibc does not strip.
    printf '%s %s %s.tailnet.oxy.tech %s.tailnet.oxy.tech.\n' "$ip" "$name" "$name" "$name" | $SUDO tee -a /etc/hosts >/dev/null
  fi
  mkdir -p "$STATE/routes"
  for port in 22 2222 3000; do
    pidfile=$STATE/routes/$slug-$port.pid
    if [ -f "$pidfile" ] && kill -0 "$(cat "$pidfile")" 2>/dev/null; then continue; fi
    setsid nohup socat "TCP-LISTEN:$port,bind=$ip,fork,reuseaddr" "EXEC:$BIN/tailscale nc $name $port" \
      >>"$STATE/routes/$slug.log" 2>&1 </dev/null &
    echo $! >"$pidfile"
  done
  say "route: $name -> $ip (22, 2222, 3000 through tailscale nc)"
}

if [ "${1:-}" = route ]; then
  shift
  [ "$#" -gt 0 ] || die "usage: cloud-session.sh route <slug>..."
  command -v socat >/dev/null 2>&1 && [ -S "$SOCKET" ] || die "run scripts/crabbox/cloud-session.sh first"
  SUDO=""
  [ "$(id -u)" -eq 0 ] || SUDO=sudo
  for s in "$@"; do route_box "$s"; done
  exit 0
fi

missing=()
for v in CRABBOX_AWS_ACCESS_KEY_ID CRABBOX_AWS_SECRET_ACCESS_KEY CRABBOX_AGENT_TS_KEY CRABBOX_COORDINATOR CRABBOX_COORDINATOR_TOKEN CRABBOX_OWNER; do
  # A value pasted into the environment's settings can carry a CR, spaces or quotes around it.
  val=$(printf '%s' "${!v:-}" | tr -d '\r' | sed -E "s/^[[:space:]\"']+//; s/[[:space:]\"']+\$//")
  printf -v "$v" '%s' "$val"
  export "${v?}"
  [ -n "$val" ] || [ "$v" = CRABBOX_OWNER ] || missing+=("$v")
done
unset val
if [ "${#missing[@]}" -gt 0 ]; then
  die "the cloud environment lacks ${missing[*]}. A person runs scripts/crabbox/cloud-env.sh on their laptop and pastes what it copies into the environment's variables (internal-docs/crabbox-control-plane.md, section 8)."
fi

# Root in a cloud session; sudo where it is not.
SUDO=""
[ "$(id -u)" -eq 0 ] || SUDO=sudo

case $(uname -m) in
  x86_64) arch=amd64 awsarch=x86_64 ;;
  aarch64 | arm64) arch=arm64 awsarch=aarch64 ;;
  *) die "unsupported machine $(uname -m)" ;;
esac
pinned() { local v="${1}_SHA256_$arch"; printf '%s' "${!v}"; }

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

# fetch <url> <file> <sha256>: download and verify, or fail.
fetch() {
  curl -fsSL --retry 3 --max-time 180 "$1" -o "$2"
  echo "$3  $2" | sha256sum -c --quiet - || die "checksum mismatch for $1"
}

# --- tools -----------------------------------------------------------------------------------------
# Every command the scripts and Crabbox run here that a cloud image may lack, with its package. The
# image has no ssh client (2026-12-16: crabbox warmup failed on "ssh-keygen": executable file not found).
pkgs=()
for pair in rsync:rsync socat:socat ssh:openssh-client ssh-keygen:openssh-client unzip:unzip \
  curl:curl git:git jq:jq python3:python3 shasum:perl; do
  command -v "${pair%%:*}" >/dev/null 2>&1 || pkgs+=("${pair#*:}")
done
if [ "${#pkgs[@]}" -gt 0 ]; then
  mapfile -t pkgs < <(printf '%s\n' "${pkgs[@]}" | sort -u)
  say "installing ${pkgs[*]}"
  $SUDO apt-get update -qq >/dev/null && $SUDO apt-get install -y -qq "${pkgs[@]}" >/dev/null
fi

if ! command -v aws >/dev/null 2>&1; then
  say "installing the AWS CLI $AWSCLI_VERSION"
  fetch "https://awscli.amazonaws.com/awscli-exe-linux-$awsarch-$AWSCLI_VERSION.zip" "$tmp/awscli.zip" "$(pinned AWSCLI)"
  command -v unzip >/dev/null 2>&1 || { $SUDO apt-get update -qq >/dev/null && $SUDO apt-get install -y -qq unzip >/dev/null; }
  (cd "$tmp" && unzip -q awscli.zip && $SUDO ./aws/install --update >/dev/null)
fi

if [ "$(crabbox --version 2>/dev/null | awk '{print $NF}')" != "$CRABBOX_VERSION" ]; then
  say "installing crabbox $CRABBOX_VERSION"
  base=https://github.com/openclaw/crabbox/releases/download/v$CRABBOX_VERSION
  asset=crabbox_${CRABBOX_VERSION}_linux_$arch.tar.gz
  fetch "$base/$asset" "$tmp/$asset" "$(pinned CRABBOX)"
  # The whole archive, not the binary alone: Crabbox finds its crabbox-runtime directory next to
  # its real path, and without it every command after the lease fails as "is not reachable over
  # SSH; is this client joined to the tailnet?" (0.85.1, remote_runtime_scope.go). The link on
  # PATH is fine: Crabbox resolves its own path through /proc/self/exe.
  rm -rf "$STATE/crabbox" && mkdir -p "$STATE/crabbox"
  tar -xzf "$tmp/$asset" -C "$STATE/crabbox"
fi
# crabbox on PATH: the real binary (exec, so /proc/self/exe still finds crabbox-runtime) with the
# oxy-playground profile and without the AWS credentials a cloud session's environment brings, which
# would otherwise win over the profile (2026-12-16: every AWS call then failed with AuthFailure). It
# also cleans the coordinator token, which stays in the session's environment as it was pasted: this
# script's cleaned copy reaches only its own process.
$SUDO rm -f "$BIN/crabbox"
{
  printf "#!/bin/sh\n# Written by scripts/crabbox/cloud-session.sh.\nreal='%s'\n" "$STATE/crabbox/crabbox"
  cat <<'EOF'
if [ -n "${CRABBOX_COORDINATOR_TOKEN:-}" ]; then
  CRABBOX_COORDINATOR_TOKEN=$(printf '%s' "$CRABBOX_COORDINATOR_TOKEN" | tr -d "\r\n\t \"'")
  export CRABBOX_COORDINATOR_TOKEN
fi
exec env -u AWS_ACCESS_KEY_ID -u AWS_SECRET_ACCESS_KEY -u AWS_SESSION_TOKEN -u AWS_SECURITY_TOKEN \
  AWS_PROFILE=oxy-playground "$real" "$@"
EOF
} | $SUDO tee "$BIN/crabbox" >/dev/null
$SUDO chmod 0755 "$BIN/crabbox"

if [ ! -x "$STATE/tailscale/tailscaled" ] || [ "$("$STATE/tailscale/tailscale" version 2>/dev/null | head -1)" != "$TAILSCALE_VERSION" ]; then
  say "installing tailscale $TAILSCALE_VERSION"
  asset=tailscale_${TAILSCALE_VERSION}_$arch.tgz
  fetch "https://pkgs.tailscale.com/stable/$asset" "$tmp/$asset" "$(pinned TAILSCALE)"
  mkdir -p "$STATE/tailscale"
  tar -xzf "$tmp/$asset" -C "$STATE/tailscale" --strip-components=1
fi

# The scripts call plain `tailscale` (lib.sh, require_private_network). This one talks to the
# userspace daemon's socket, which the stock CLI would not find.
$SUDO tee "$BIN/tailscale" >/dev/null <<EOF
#!/bin/sh
exec "$STATE/tailscale/tailscale" --socket="$SOCKET" "\$@"
EOF
$SUDO chmod 0755 "$BIN/tailscale"

# --- AWS: the profile the scripts name ------------------------------------------------------------
mkdir -p "$HOME/.aws"
umask 077
python3 - "$HOME/.aws/credentials" "$HOME/.aws/config" <<'PY'
import configparser, os, sys
creds_path, config_path = sys.argv[1], sys.argv[2]
creds = configparser.ConfigParser()
creds.read(creds_path)
creds["oxy-playground"] = {
    "aws_access_key_id": os.environ["CRABBOX_AWS_ACCESS_KEY_ID"],
    "aws_secret_access_key": os.environ["CRABBOX_AWS_SECRET_ACCESS_KEY"],
}
with open(creds_path, "w") as f:
    creds.write(f)
config = configparser.ConfigParser()
config.read(config_path)
config["profile oxy-playground"] = {"region": "us-west-2"}
with open(config_path, "w") as f:
    config.write(f)
PY
umask 022
# Credentials in the environment win over a profile in the AWS CLI and SDKs, so ones the session
# inherits would replace the agent key. Named here; the check below runs without them, and so do
# crabbox (the wrapper above) and the scripts in scripts/crabbox (lib.sh).
inherited=$(env | sed -n -E 's/^(AWS_(ACCESS_KEY_ID|SECRET_ACCESS_KEY|SESSION_TOKEN|SECURITY_TOKEN|CREDENTIAL_EXPIRATION))=.*/\1/p' | tr '\n' ' ')
if ! env -u AWS_ACCESS_KEY_ID -u AWS_SECRET_ACCESS_KEY -u AWS_SESSION_TOKEN -u AWS_SECURITY_TOKEN \
  AWS_PROFILE=oxy-playground aws sts get-caller-identity --query Arn --output text >/dev/null; then
  # The shape of what arrived, never any of the value: a key id is 20 characters starting AKIA, a
  # secret 40.
  akia=no
  case $CRABBOX_AWS_ACCESS_KEY_ID in AKIA*) akia=yes ;; esac
  die "AWS refused the crabbox-cloud-agent key. CRABBOX_AWS_ACCESS_KEY_ID: ${#CRABBOX_AWS_ACCESS_KEY_ID} characters, AKIA prefix: $akia; CRABBOX_AWS_SECRET_ACCESS_KEY: ${#CRABBOX_AWS_SECRET_ACCESS_KEY} characters; inherited AWS variables: ${inherited:-none}. Expected 20, yes, 40. Otherwise the key was rotated: run cloud-env.sh again."
fi
if [ -n "$inherited" ]; then
  say "the session's own ${inherited}stay for other tools; crabbox and the scripts in scripts/crabbox use the profile"
fi
say "AWS profile oxy-playground: crabbox-cloud-agent"

# --- the private network ---------------------------------------------------------------------------
mkdir -p "$STATE"
if ! tailscale status >/dev/null 2>&1; then
  say "starting tailscaled (userspace networking)"
  nohup "$STATE/tailscale/tailscaled" --tun=userspace-networking --statedir="$STATE/tailscaled" \
    --socket="$SOCKET" >"$STATE/tailscaled.log" 2>&1 &
  for _ in $(seq 1 20); do [ -S "$SOCKET" ] && break; sleep 0.5; done
  [ -S "$SOCKET" ] || die "tailscaled did not start; see $STATE/tailscaled.log"
fi

backend=$(tailscale status --json 2>/dev/null | python3 -c 'import json,sys; print(json.load(sys.stdin).get("BackendState",""))' || true)
if [ "$backend" != Running ]; then
  host="agent-$(printf '%s' "${CRABBOX_OWNER:-cloud}" | cut -d@ -f1 | tr -c 'a-z0-9\n' '-')-$(head -c4 /dev/urandom | od -An -tx1 | tr -d ' \n')"
  say "joining the private network as $host (tag:agent, ephemeral)"
  # The key is read from a file, never put on a command line where ps would show it.
  # Written mode 0600 from the start, into $tmp, which the EXIT trap removes even when `up` fails.
  (umask 077 && printf '%s' "$CRABBOX_AGENT_TS_KEY" >"$tmp/authkey")
  tailscale up --login-server="$CONTROL_URL" --auth-key="file:$tmp/authkey" --hostname="$host" \
    --accept-dns=false --timeout=60s ||
    die "could not join the private network; see $STATE/tailscaled.log. An expired key shows as 'invalid key' (cloud-env.sh prints the current one)."
  rm -f "$tmp/authkey"
fi

# SSH to a box: Crabbox reaches it at its tailnet address (100.64.0.0/10) or name.
mkdir -p "$HOME/.ssh" && chmod 700 "$HOME/.ssh"
touch "$HOME/.ssh/config" && chmod 600 "$HOME/.ssh/config"
if ! grep -q 'crabbox cloud-session' "$HOME/.ssh/config"; then
  cat >>"$HOME/.ssh/config" <<EOF

# crabbox cloud-session: a box's tailnet address, through the userspace tailscaled. Its names
# go through the forwarder that cloud-session.sh route sets up, so need nothing here.
Host 100.*
  ProxyCommand $BIN/tailscale nc %h %p
EOF
fi

# --- the coordinator -------------------------------------------------------------------------------
# As coordinator-login.sh leaves a laptop: the coordinator in registered mode (it records boxes, the
# client creates them). The token stays in the environment, not in this file.
cfg=$(crabbox config path 2>/dev/null || echo "$HOME/.config/crabbox/config.yaml")
mkdir -p "$(dirname "$cfg")"
if ! grep -q '^broker:' "$cfg" 2>/dev/null; then
  printf 'broker:\n    url: %s\n    mode: registered\n' "$CRABBOX_COORDINATOR" >>"$cfg"
  chmod 600 "$cfg"
fi
crabbox whoami >/dev/null 2>&1 ||
  die "the Crabbox coordinator refused CRABBOX_COORDINATOR_TOKEN (crabbox whoami). It may have expired: run scripts/crabbox/coordinator-login.sh on a laptop, then cloud-env.sh again."

say "ready: $(tailscale status --json | python3 -c 'import json,sys; s=json.load(sys.stdin)["Self"]; print(s["DNSName"].rstrip("."), s["TailscaleIPs"][0])')"
say "next: export AWS_PROFILE=oxy-playground; scripts/crabbox/up.sh <slug>, or scripts/crabbox/rjust <recipe>"
