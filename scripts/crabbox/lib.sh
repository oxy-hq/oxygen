# shellcheck shell=bash
# Sourced by up.sh and refresh-cache.sh on the laptop. Run from the repo root.

# Where the boxes run: Singapore, the AWS region nearest the people who use them. Measured from Vietnam on
# 2026-12-03: 28 ms to a box there against 213 ms to one in Oregon, and one `crabbox run` took 13 s
# against 36 s.
CRABBOX_REGION=ap-southeast-1

# A Claude Code cloud session's environment brings AWS credentials of its own, which win over the
# oxy-playground profile that cloud-session.sh writes from the agent key: every AWS call then failed with
# AuthFailure (2026-12-16). The scripts here need only that profile. Nothing on a laptop.
if [ "${CLAUDE_CODE_REMOTE:-}" = true ] || [ "${CRABBOX_CLOUD_SESSION_FORCE:-}" = 1 ]; then
  unset AWS_ACCESS_KEY_ID AWS_SECRET_ACCESS_KEY AWS_SESSION_TOKEN AWS_SECURITY_TOKEN
  export AWS_PROFILE=oxy-playground
  # A value pasted into the environment's settings can carry a CR, spaces or quotes. cloud-session.sh
  # cleans only its own copies; these two are read again here (tag_box_owner) and by Crabbox. Neither a
  # token nor an email has a space or a quote of its own.
  for v in CRABBOX_COORDINATOR_TOKEN CRABBOX_OWNER; do
    [ -n "${!v:-}" ] || continue
    printf -v "$v" '%s' "$(printf '%s' "${!v}" | tr -d "\r\n\t \"'")"
    export "${v?}"
  done
  unset v
fi
# Where the build cache bucket and the private-network key are. They stayed in Oregon: CI writes the cache
# from runners in the US, and a box in Singapore downloads it in parallel byte ranges, which makes the
# distance cost seconds (prepare-workdir.sh).
CRABBOX_CACHE_REGION=us-west-2
# The build cache: three archives per cache under oxygen-internal/<id>/, and oxygen-internal/latest.json
# naming the newest. The bucket is terraform-managed (infrastructure repo,
# oxy-workload/618867225814/us-west-2/oxy-playground/crabbox-cache.tf).
CRABBOX_CACHE_BUCKET=${CRABBOX_CACHE_BUCKET:-oxy-playground-crabbox-cache}
CRABBOX_CACHE_ROOT=oxygen-internal
# shellcheck disable=SC2034  # read by the scripts that source this file
CRABBOX_CACHE_ARCHIVES="target-build target-incremental cargo-home"

# The most Crabbox boxes that may run in the account at once. up.sh refuses to lease one more.
# The check runs on the laptop, so a bare `crabbox warmup` is not held to it, and two up.sh started in
# the same second can both pass. 16 is four boxes for each of four engineers (CRABBOX_MAX_BOXES_PER_PERSON).
# What AWS itself enforces is the account's on-demand vCPU quota in the boxes' region. On 2026-12-04 it
# was 64, room for eight standard boxes or four large ones, and an increase to 256 was requested that day.
# Until AWS grants it, a box beyond the quota is refused by AWS with VcpuLimitExceeded, and lease_box
# says so in plain words. See "Limits and cost" in the skill.
CRABBOX_MAX_BOXES=${CRABBOX_MAX_BOXES:-16}

# One line per Crabbox box that is running or starting in the account: slug, instance type, launch time.
# Crabbox tags every instance it launches with crabbox=true and slug=<slug> (read 2026-12-01).
running_boxes() {
  # shellcheck disable=SC2016  # the backticks are JMESPath literals, not a command substitution
  aws ec2 describe-instances --region "$CRABBOX_REGION" \
    --filters Name=tag:crabbox,Values=true Name=instance-state-name,Values=pending,running \
    --query 'Reservations[].Instances[].[Tags[?Key==`slug`]|[0].Value,InstanceType,LaunchTime]' --output text
}

# slug_has_box <slug> < running_boxes output: whether a box carries exactly this slug. Exactly, because
# Crabbox gives a second box for a taken slug a suffixed one (luong-oltp-ui-6c5b next to luong-oltp-ui).
slug_has_box() { awk -v slug="$1" '$1 == slug { found = 1 } END { exit !found }'; }

# The most boxes one person may run at once. up.sh refuses to lease one more. 4, chosen on 2026-12-04:
# a person's app box, the box rjust shares, and boxes for their agents. The account runs 16 at once
# (CRABBOX_MAX_BOXES), which is this limit for four engineers.
# 0 turns the check off.
# A person is whoever is signed in to the team's Crabbox coordinator on the laptop
# (scripts/crabbox/coordinator-login.sh). The coordinator records every box a signed-in laptop leases
# under the GitHub account of that sign-in (github:<numeric id>): the coordinator reads the owner from
# the token it signed at sign-in, and ignores any owner the laptop sends with it (crabbox docs,
# features/auth-admin.md, "Identity sent to the broker"; only the coordinator's admin token lets the
# sender name the owner).
# The coordinator itself cannot refuse the box: its own per-owner limits cover only boxes it creates, and
# ours are created by the laptop. So, like CRABBOX_MAX_BOXES, this is a check on the laptop: a bare
# `crabbox warmup` is not held to it, and a box leased before the laptop signed in is not counted.
# Nor is a box that is still starting: Crabbox records a box once it answers, which on 2026-12-04 was
# 82 s, 85 s and 220 s after its launch, and a second up.sh in that time passes.
CRABBOX_MAX_BOXES_PER_PERSON=${CRABBOX_MAX_BOXES_PER_PERSON:-4}

# coordinator_failure <crabbox's error output>: why a question to the coordinator failed. Returns 2 when
# this laptop is not signed in (no coordinator in its config, or the coordinator answers 401: no token,
# or one that expired). Returns 1 for anything else, after printing the output on stderr: the coordinator
# is unreachable or answered with an error.
coordinator_failure() {
  case "$1" in
    *"requires a configured coordinator"* | *"http 401"*) return 2 ;;
  esac
  printf '%s\n' "$1" >&2
  return 1
}

# person_boxes <running_boxes output>: the slugs, one per line, of the boxes the person signed in on this
# laptop runs now. A box counts when the coordinator has a live record of it under that person and a box
# with that slug runs in AWS: a record can outlive its box. Returns as coordinator_failure does when the
# coordinator cannot be asked.
# `crabbox list` reads AWS, not the coordinator, while the laptop's mode is `registered`
# (coordinator-login.sh). CRABBOX_COORDINATOR_MODE=managed makes this one read-only command ask the
# coordinator. It answers an admin with everyone's records, so they are filtered by owner here.
person_boxes() {
  local running=$1 who owner leases err msg
  err=$(mktemp "${TMPDIR:-/tmp}/crabbox-coordinator.XXXXXX")
  if ! who=$(crabbox whoami --json 2>"$err") ||
    ! leases=$(CRABBOX_COORDINATOR_MODE=managed crabbox list --provider aws --json 2>"$err"); then
    msg=$(cat "$err")
    rm -f "$err"
    coordinator_failure "$msg"
    return
  fi
  rm -f "$err"
  owner=$(json_field "$who" owner)
  if [ -z "$owner" ]; then
    coordinator_failure "crabbox whoami did not name the signed-in person"
    return
  fi
  # shellcheck disable=SC2046  # one argument per running slug
  python3 -c '
import json, sys
owner, running = sys.argv[1], set(sys.argv[2:])
leases = json.load(sys.stdin)
mine = {l.get("slug") for l in leases if l.get("owner") == owner and l.get("slug") in running}
print("\n".join(sorted(mine)), end="")' "$owner" $(awk '{ print $1 }' <<<"$running") <<<"$leases" 2>/dev/null ||
    coordinator_failure "crabbox list did not print the coordinator's records as JSON"
}

# person_box_count <running_boxes output>: how many boxes the person signed in on this laptop runs now.
person_box_count() {
  local mine
  mine=$(person_boxes "$1") || return
  printf '%s' "$mine" | grep -c . || true
}

# require_room_for_person <running_boxes output>: exit 1 when the person signed in on this laptop already
# runs CRABBOX_MAX_BOXES_PER_PERSON boxes, or is not signed in to the coordinator: the limit only means
# something if everyone is counted. A coordinator that is down stops nobody: it is a NOTE, and the
# account-wide limit still applies.
require_room_for_person() {
  local running=$1 mine rc=0 count
  [ "$CRABBOX_MAX_BOXES_PER_PERSON" != 0 ] || return 0
  mine=$(person_boxes "$running") || rc=$?
  if [ "$rc" = 2 ]; then
    echo "This laptop is not signed in to the Crabbox coordinator, which counts each person's boxes. Not leasing one." >&2
    echo "Sign in once (GitHub, in your browser): scripts/crabbox/coordinator-login.sh" >&2
    exit 1
  elif [ "$rc" != 0 ]; then
    echo "NOTE: the Crabbox coordinator could not be asked (the error is above), so the limit of $CRABBOX_MAX_BOXES_PER_PERSON per person was not checked."
    return 0
  fi
  count=$(printf '%s' "$mine" | grep -c . || true)
  [ "$count" -ge "$CRABBOX_MAX_BOXES_PER_PERSON" ] || return 0
  {
    echo "Crabbox boxes you run: $count. The limit is $CRABBOX_MAX_BOXES_PER_PERSON per person. Not leasing another one."
    echo "Yours, by the coordinator's record:"
    echo "$mine"
    echo "Stop one you no longer need: AWS_PROFILE=${AWS_PROFILE:-oxy-playground} scripts/crabbox/down.sh <slug>"
  } >&2
  exit 1
}

# owner_from_arn <arn>: who an AWS caller is, as CloudTrail names them. The session name of an assumed
# role (an SSO login: arn:...:assumed-role/AWSReservedSSO_.../tay@oxy.tech -> tay@oxy.tech), the user name
# of an IAM user, else the whole ARN. scripts/crabbox/usage.sh reads the owner of a box from its
# RunInstances event the same way, so a tagged box and an untagged one count under the same name. The
# exception is a box leased from a cloud session, whose identity is the shared crabbox-cloud-agent:
# usage.sh counts it under its cloud/<email> tag (tag_box_owner).
owner_from_arn() {
  case $1 in
    arn:aws:sts::*:assumed-role/*/* | arn:aws:iam::*:user/*) printf '%s\n' "${1##*/}" ;;
    *) printf '%s\n' "$1" ;;
  esac
}

# tag_box_owner <slug>: tag the box that runs under <slug> with crabbox:owner (the AWS identity that leased
# it) and crabbox:slug, so the box names its leaser while it exists (the console, describe-instances, and
# cost allocation tags if the payer account turns them on). Crabbox has no option to add EC2 tags at
# launch (0.84.0: CRABBOX_OWNER only names the owner to the optional coordinator), so the laptop tags the
# box right after the lease, with its own credentials: the box gets none. The AWS identity and not the git
# email, because AWS checked it (git's user.email is whatever the laptop says) and it is the name the
# box's RunInstances event records, which is what usage.sh reads for boxes that are already gone.
# Run only for a box this up.sh just leased: tagging a box someone else leased would rename its owner.
tag_box_owner() {
  local slug=$1 arn owner ids
  arn=$(aws sts get-caller-identity --query Arn --output text) || return 1
  owner=$(owner_from_arn "$arn")
  # A cloud session leases with the shared crabbox-cloud-agent key (cloud-session.sh), so the AWS
  # identity names no person; CRABBOX_OWNER, from the person's own cloud environment, does.
  if [ "$owner" = crabbox-cloud-agent ] && [ -n "${CRABBOX_OWNER:-}" ]; then owner="cloud/$CRABBOX_OWNER"; fi
  ids=$(aws ec2 describe-instances --region "$CRABBOX_REGION" \
    --filters Name=tag:crabbox,Values=true "Name=tag:slug,Values=$slug" Name=instance-state-name,Values=pending,running \
    --query 'Reservations[].Instances[].InstanceId' --output text) || return 1
  [ -n "$ids" ] || { echo "no running box carries slug $slug" >&2; return 1; }
  # shellcheck disable=SC2086  # one word per instance id
  aws ec2 create-tags --region "$CRABBOX_REGION" --resources $ids \
    --tags "Key=crabbox:owner,Value=$owner" "Key=crabbox:slug,Value=$slug" || return 1
  echo "tagged $ids crabbox:owner=$owner crabbox:slug=$slug"
}

# The boxes join the company's private network (Headscale) and are reached there, not at their public
# address (.crabbox.yaml, `tailscale:`). Crabbox's SSH rule in the shared security group follows the
# address of whichever laptop leased last, so a box reached at its public address is cut off when someone
# on another address leases one (2026-12-02: four swaps in 70 minutes, across two people).
CRABBOX_CONTROL_URL=${CRABBOX_CONTROL_URL:-https://headscale.ops.oxy.tech}
CRABBOX_TAILNET_DOMAIN=tailnet.oxy.tech
# The pre-auth key a box joins with, made by hand in Headscale and kept in SSM, as the dev and prod subnet
# routers' keys are (infrastructure repo, docs/manual-secrets.md): tag:crabbox, reusable, ephemeral, 90 days.
# Crabbox puts it in the box's user data, where any code on the box can read it. Accepted (2026-12-02): a
# device that joins with it gets only tag:crabbox, which the policy lets open no connection, and which
# members reach on 22, 2222 and 3000 only. Rotate it if a box may have run something hostile.
CRABBOX_TAILNET_KEY_PARAM=/oxy-playground/tailscale/crabbox-authkey

# cloud_route_box <slug>: in a Claude Code cloud session, make crabbox-<slug> reachable. The session's
# Tailscale runs in userspace, with no route to the box and no MagicDNS, and Crabbox dials the box
# directly while it boots (cloud-session.sh, "route"). Nothing on a laptop.
cloud_route_box() {
  [ "${CLAUDE_CODE_REMOTE:-}" = true ] || [ "${CRABBOX_CLOUD_SESSION_FORCE:-}" = 1 ] || return 0
  "$(dirname "${BASH_SOURCE[0]}")/cloud-session.sh" route "$1"
}

# cloud_route_leased <slug>: copies Crabbox's lease output through, and in a cloud session routes each
# other slug it names as soon as it names it. Crabbox leases under a suffixed slug (<slug>-a804, up.sh)
# when the name is still held, and its `provisioning` line names it before the bootstrap wait dials the
# box by that name, which up.sh's first cloud_route_box did not route.
cloud_route_leased() {
  local line s routed=" $1 "
  while IFS= read -r line; do
    printf '%s\n' "$line"
    case $line in
      provisioning\ *\ slug=* | leased\ *\ slug=*)
        s=${line#* slug=}
        s=${s%% *}
        case $routed in *" $s "*) continue ;; esac
        routed="$routed$s "
        cloud_route_box "$s" || echo "NOTE: could not route crabbox-$s through the private network"
        ;;
    esac
  done
}

# Exit unless this laptop is signed in to the company's private network: every command after the lease
# reaches the box there.
require_private_network() {
  local dns
  if ! command -v tailscale >/dev/null 2>&1; then
    echo "The tailscale command is not installed. This laptop must be on the company's private network: see" >&2
    echo "scripts/crabbox/README.md, \"Set up once\"." >&2
    exit 1
  fi
  dns=$(tailscale status --json 2>/dev/null | python3 -c '
import json, sys
try:
    s = json.load(sys.stdin)
except ValueError:
    sys.exit(0)
if s.get("BackendState") == "Running":
    print((s.get("Self") or {}).get("DNSName", ""))') || true
  case "$dns" in
    *."$CRABBOX_TAILNET_DOMAIN".) ;;
    *)
      echo "This laptop is not on the company's private network (tailscale status: ${dns:-not running})." >&2
      echo "Join it once: tailscale login --login-server $CRABBOX_CONTROL_URL (scripts/crabbox/README.md, \"Set up once\")." >&2
      exit 1
      ;;
  esac
}

# Print the pre-auth key a new box joins with. Read with the laptop's own SSO session; never printed by up.sh.
crabbox_tailnet_key() {
  aws ssm get-parameter --region "$CRABBOX_CACHE_REGION" --name "$CRABBOX_TAILNET_KEY_PARAM" --with-decryption \
    --query Parameter.Value --output text
}

# Where a new box may launch: Graviton only, only types with local NVMe (the build directory needs it, and
# Crabbox's own --class names resolve to families without one), across the three public subnets of the
# account's default VPC in Singapore. A zone can be out of one type while the next has it (seen in
# us-west-2a on 2026-12-02). All the types below are offered in all three zones.
CRABBOX_SUBNETS=${CRABBOX_SUBNETS:-subnet-05e80759530c4e4ba subnet-02cdf4b6cb081e47c subnet-0863b4269b13426c3} # ap-southeast-1a, 1b, 1c

# Box sizes: a size is an ordered list of exact instance types (Crabbox's --type is exact, so lease_box
# walks the list on a capacity error). up.sh --size <name> or CRABBOX_SIZE picks one; CRABBOX_SERVER_TYPES,
# when set, replaces the list and wins over both. `up.sh --sizes` prints the table.
# Measured in Singapore on 2026-12-03, same cache, one build at a time:
#                                          m7gd.2xl  m8gd.2xl  m9gd.2xl  c9gd.4xl
#   vCPU / GiB                             8 / 32    8 / 32    8 / 32    16 / 32
#   first build after restore (71 crates)  192 s     161 s     90 s      95 s
#   edit in crates/composition/config-loader (14 crates)        12.3 s    9.1 s     6.1 s     5.2 s
#   cargo check -p oxy-server from nothing 245 s     189 s     119 s     118 s
# One build gains nothing from 16 vCPUs; they pay only when several builds run at once, which is why
# `large` exists (the box rjust shares between worktrees: 3 build slots, shared-box.sh "BUILD SLOTS").
# small (m9gd.xlarge, 4 vCPU, 16 GiB), measured 2026-12-04 with the app and Postgres running: edit in crates/composition/config-loader
# 8.5 s, in crates/kernel/shared 18.5 s, cargo test -p oxy-authn 5.7 s, a dev-profile oxy-server build from nothing
# 9 min 21 s; peak memory 6.3 GiB of 15.6 (sampled every second), no swap, nothing killed. Not measured: release
# builds, several builds at once (CI found 16 GiB too little for its Rust jobs).
CRABBOX_DEFAULT_SIZE=standard
CRABBOX_SIZES="small standard large"

# size_types <size>: the instance types of a size, in the order lease_box tries them. Fails for a name
# that is not a size.
size_types() {
  case $1 in
    small) echo "m9gd.xlarge m8gd.xlarge" ;;
    standard) echo "m9gd.2xlarge m8gd.2xlarge" ;;
    large) echo "c9gd.4xlarge m9gd.4xlarge m9gd.2xlarge" ;;
    *) return 1 ;;
  esac
}

# size_use <size>: when to pick it.
size_use() {
  case $1 in
    small) echo "Web changes and light Rust work, one build at a time; cheapest. About 1.4x slower per edit than standard. 16 GiB: never run several builds at once or a release build on it." ;;
    standard) echo "One person, one build at a time, the app running. The default." ;;
    large) echo "Several builds at once, as on the box rjust shares between worktrees." ;;
  esac
}

# type_spec <type>: vCPUs, memory in GiB and on-demand Linux price per hour in Singapore (AWS pricing
# API, 2026-12-04); the 200 GB root volume adds about $0.026 an hour.
type_spec() {
  case $1 in
    m9gd.xlarge) echo "4 16 0.314" ;;
    m8gd.xlarge) echo "4 16 0.288" ;;
    m9gd.2xlarge) echo "8 32 0.627" ;;
    m8gd.2xlarge) echo "8 32 0.576" ;;
    c9gd.4xlarge) echo "16 32 0.997" ;;
    m9gd.4xlarge) echo "16 64 1.255" ;;
  esac
}

# size_line <size>: "<size>: <type>, <n> vCPU, <n> GiB, about $<p> an hour" for the first type of a size.
size_line() {
  local type vcpu mem price
  type=$(size_types "$1" | cut -d' ' -f1)
  read -r vcpu mem price <<<"$(type_spec "$type")"
  echo "$1: $type, $vcpu vCPU, $mem GiB, about \$$price an hour"
}

# print_sizes: every size, one line of numbers and one line on when to use it.
print_sizes() {
  local size mark
  for size in $CRABBOX_SIZES; do
    mark=""
    [ "$size" != "$CRABBOX_DEFAULT_SIZE" ] || mark=" (default)"
    echo "$(size_line "$size")$mark"
    echo "    $(size_use "$size")"
  done
  echo "Pick one: up.sh --size <name> <slug>, or CRABBOX_SIZE=<name>. CRABBOX_SERVER_TYPES=\"<type> ...\" names exact types and wins over both."
}

# require_size <size>: exit 1 with the valid names unless it is a size.
require_size() {
  size_types "$1" >/dev/null 2>&1 || {
    echo "Unknown size '$1'. The sizes are: $CRABBOX_SIZES (up.sh --sizes says when to use each)." >&2
    exit 1
  }
}

# server_types: what lease_box tries, in order: $CRABBOX_SERVER_TYPES when set, else the types of
# $CRABBOX_SIZE (default $CRABBOX_DEFAULT_SIZE).
server_types() {
  if [ -n "${CRABBOX_SERVER_TYPES:-}" ]; then
    echo "$CRABBOX_SERVER_TYPES"
  else
    size_types "${CRABBOX_SIZE:-$CRABBOX_DEFAULT_SIZE}"
  fi
}

# note_size_not_applied <slug> <running_boxes output>: a NOTE when a size was asked for (--size or
# CRABBOX_SIZE) and the slug already has a box with a different number of vCPUs. up.sh keeps using that
# box, so without this line the person who asked for `large` would think they got it. Silent when the
# box has the size's vCPUs (rjust asks for `large` on every run), and when CRABBOX_SERVER_TYPES names the
# types, which overrides the size anyway.
note_size_not_applied() {
  local slug=$1 type want have
  [ -n "${CRABBOX_SIZE:-}" ] && [ -z "${CRABBOX_SERVER_TYPES:-}" ] || return 0
  type=$(awk -v slug="$slug" '$1 == slug { print $2; exit }' <<<"$2")
  want=$(type_spec "$(size_types "$CRABBOX_SIZE" | cut -d' ' -f1)" | cut -d' ' -f1)
  have=$(type_spec "$type" | cut -d' ' -f1)
  [ "$want" != "$have" ] || return 0
  echo "NOTE: $slug already has a box (${type:-type unknown}, ${have:-?} vCPU) and keeps it. The size '$CRABBOX_SIZE' ($want vCPU) applies only to a new lease: run down.sh $slug first to change it."
}

# announce_size: the line up.sh prints before it leases a box.
announce_size() {
  local size=${CRABBOX_SIZE:-$CRABBOX_DEFAULT_SIZE}
  if [ -n "${CRABBOX_SERVER_TYPES:-}" ]; then
    echo "Box types from CRABBOX_SERVER_TYPES: $CRABBOX_SERVER_TYPES (the size is ignored)"
  else
    echo "Box size: $(size_line "$size"). Another: up.sh --size <name> (up.sh --sizes lists them)"
  fi
}

# Open UDP 41641, the port Tailscale on a box listens on, in the security group Crabbox puts its boxes in
# (`crabbox-runners`, one per VPC, which Crabbox creates on the first lease there). Crabbox itself opens
# only SSH, and only to the leasing laptop's address. Without this port a laptop whose router gives every
# destination a different outside port cannot reach the box directly, and everything goes through a
# Tailscale relay: measured 2026-12-03 from such a network, the first sync took 157 s through the relay
# and 25 s directly, and sending 100 MiB 80 s against 6 s. WireGuard answers only peers of the private
# network, so the open port admits nobody else. Crabbox removes only its own SSH rules from the group, so
# the rule stays; adding it again is refused as a duplicate, which is fine.
allow_direct_connections() {
  local sg err
  for sg in $(aws ec2 describe-security-groups --region "$CRABBOX_REGION" --filters Name=group-name,Values=crabbox-runners \
    --query 'SecurityGroups[].GroupId' --output text 2>/dev/null); do
    err=$(aws ec2 authorize-security-group-ingress --region "$CRABBOX_REGION" --group-id "$sg" --ip-permissions \
      'IpProtocol=udp,FromPort=41641,ToPort=41641,IpRanges=[{CidrIp=0.0.0.0/0,Description=Tailscale WireGuard: direct connections to boxes}]' \
      2>&1 >/dev/null) || case "$err" in
      *InvalidPermission.Duplicate*) ;;
      *) echo "NOTE: could not open UDP 41641 on $sg, so the box may be reached through a relay, which is slow: $err" ;;
    esac
  done
}

# Say so when the laptop reaches the box through a Tailscale relay and not directly: every sync and every
# command is then several times slower, and the cause is the network, not the box.
note_if_relayed() {
  local slug=$1 out
  command -v tailscale >/dev/null 2>&1 || return 0
  out=$(tailscale ping --c 5 --timeout 3s "crabbox-$slug" 2>&1 | tail -1) || true
  case "$out" in
    *"via DERP"* | *"not established"*)
      echo "NOTE: this laptop reaches crabbox-$slug through a Tailscale relay, not directly, so syncs are slow"
      echo "(about 1 MiB/s). Another network, or a router with UPnP or NAT-PMP on, usually gives a direct path."
      ;;
  esac
}

# stopped_box_listed <slug>: succeeds when this laptop's `tailscale status` lists crabbox-<slug>, exactly,
# as offline. Fails when it is absent or online, or when tailscale is missing or cannot answer.
stopped_box_listed() {
  command -v tailscale >/dev/null 2>&1 || return 1
  tailscale status --json 2>/dev/null | python3 -c '
import json, sys
want = "crabbox-" + sys.argv[1]
try:
    peers = (json.load(sys.stdin).get("Peer") or {}).values()
except ValueError:
    sys.exit(1)
for p in peers:
    names = {p.get("HostName", ""), (p.get("DNSName") or "").split(".")[0]}
    if want in names and not p.get("Online"):
        sys.exit(0)
sys.exit(1)
' "$1"
}

# wait_for_stale_name <slug>: before leasing a new box, wait for a stopped box of the same name to leave the
# private network. Headscale keeps its node, offline, for 5 minutes (ephemeral.inactivity_timeout) plus its cleanup pass, 336 s when measured, and
# a new box cannot take the name meanwhile: on 2026-12-04 such a lease hung at boot for about 20 minutes.
# CRABBOX_STALE_NAME_WAIT (seconds, default 480) is the limit; CRABBOX_STALE_NAME_INTERVAL (default 10) the poll.
wait_for_stale_name() {
  local slug=$1 limit=${CRABBOX_STALE_NAME_WAIT:-480} interval=${CRABBOX_STALE_NAME_INTERVAL:-10} waited=0
  [ "${CRABBOX_NETWORK:-tailscale}" != public ] || return 0
  stopped_box_listed "$slug" || return 0
  echo "waiting for the stopped box crabbox-$slug to leave the private network (up to ${limit}s; it usually takes about 6 minutes) before leasing the same name again"
  while stopped_box_listed "$slug"; do
    if [ "$waited" -ge "$limit" ]; then
      echo "crabbox-$slug is still listed as offline on the private network after ${limit}s. Pick a different slug, or try again later." >&2
      return 1
    fi
    sleep "$interval"
    waited=$((waited + interval))
  done
}

# lease_box <slug>: crabbox warmup (with --ttl $CRABBOX_LEASE_TTL when set; Crabbox caps it at
# $CRABBOX_MAX_TTL, 4h unless raised, 24h at most), trying each type in each subnet until one launches. Only a capacity
# answer (the errors Crabbox itself treats as retryable for capacity) moves on; any other failure stops.
lease_box() {
  local slug=$1 type subnet out rc types
  types=$(server_types) || return 1
  out=$(mktemp "${TMPDIR:-/tmp}/crabbox-warmup.XXXXXX")
  for type in $types; do
    for subnet in $CRABBOX_SUBNETS; do
      echo "leasing $type in $subnet"
      rc=0
      CRABBOX_AWS_SUBNET_ID=$subnet crabbox warmup --provider aws --slug "$slug" --type "$type" ${CRABBOX_LEASE_TTL:+--ttl "$CRABBOX_LEASE_TTL"} 2>&1 | tee "$out" || rc=$?
      if [ "$rc" = 0 ]; then
        rm -f "$out"
        allow_direct_connections
        return 0
      fi
      if grep -q 'VcpuLimitExceeded' "$out"; then
        echo "AWS refused the box: the account's on-demand vCPU quota in $CRABBOX_REGION is used up by the boxes" >&2
        echo "already running (crabbox list --provider aws). Stop one, or wait for the quota increase." >&2
      fi
      if ! grep -q -E 'InsufficientInstanceCapacity|UnfulfillableCapacity|Unsupported' "$out"; then
        rm -f "$out"
        return "$rc"
      fi
      echo "no $type capacity there; trying the next place"
    done
  done
  rm -f "$out"
  echo "no capacity for $types in any of $CRABBOX_SUBNETS" >&2
  return 1
}

sha256_stdin() { shasum -a 256 | cut -d' ' -f1; }

# On macOS, hold the laptop awake until the calling script exits. A laptop that sleeps drops the SSH
# connection, the script fails with "Network is unreachable", and the command on the box is left half
# done (2026-11-30: up.sh failed 10 minutes in). -s only has an effect on AC power.
keep_laptop_awake() {
  command -v caffeinate >/dev/null 2>&1 || return 0
  caffeinate -i -s -w $$ >/dev/null 2>&1 &
}

# The keys below say what a cache was built from. refresh-cache.sh stores them in latest.json and in the
# cache itself (target/.crabbox-cache.json); up.sh compares them with the tree being synced.

# The compiler. Artifacts are reusable only between identical compilers.
rust_key() { sed -n 's/^channel *= *"\(.*\)"/\1/p' rust-toolchain.toml; }

# The private git dependencies (repo and revision) in Cargo.lock. The box cannot fetch them.
private_git_revs() {
  sed -nE 's#^source = "git\+https://github.com/oxy-hq/([^/?\#"]+)([?\#][^"]*)?\#([0-9a-f]+)"$#\1 \3#p' Cargo.lock |
    sed -E 's#\.git # #' | sort -u
}
private_git_key() { private_git_revs | sha256_stdin; }

cargo_lock_key() { sha256_stdin <Cargo.lock; }

# Prints latest.json, or nothing when there is no cache (or no bucket yet).
cache_latest() { aws s3 cp --region "$CRABBOX_CACHE_REGION" "s3://$CRABBOX_CACHE_BUCKET/$CRABBOX_CACHE_ROOT/latest.json" - 2>/dev/null || true; }

# json_field <json> <field>: the value of a string field in the one-line JSON these scripts write.
json_field() { sed -n "s/.*\"$2\":\"\([^\"]*\)\".*/\1/p" <<<"$1"; }

# Two refreshes can run at once (two people, or an agent and a person), and they finish in any order.
# Without the two guards below, a refresh of an older commit that finished last pointed latest.json
# back at its own cache, and the pruning ("keep the two newest by name") could then delete the very
# cache latest.json named, so every new box failed its restore instead of only building more.

# cache_is_older <commit> <other>: whether <commit> is a strict ancestor of <other>, that is, a cache
# of <commit> would move latest.json backwards. Fetches <other> when this checkout lacks it. A commit
# that cannot be found or is unrelated (a CACHE_ANY_REF build) does not count as older.
cache_is_older() {
  local commit=$1 other=$2
  [ -n "$other" ] && [ "$commit" != "$other" ] || return 1
  git cat-file -e "$other^{commit}" 2>/dev/null || git fetch --quiet origin "$other" 2>/dev/null || true
  git cat-file -e "$other^{commit}" 2>/dev/null || return 1
  git merge-base --is-ancestor "$commit" "$other"
}

# publish_latest <json> <commit>: point latest.json at a new cache, unless it already names a newer
# commit. Read and write are one compare-and-swap (S3 conditional writes: If-Match on the ETag read,
# If-None-Match when there is none yet), so a refresh that finishes in between makes this one read
# again instead of being overwritten. Returns 0 when published, 2 when latest.json was left as it is.
publish_latest() {
  local new=$1 commit=$2 key=$CRABBOX_CACHE_ROOT/latest.json dir etag current cond attempt
  dir=$(mktemp -d "${TMPDIR:-/tmp}/crabbox-latest.XXXXXX")
  printf '%s\n' "$new" >"$dir/new.json"
  for attempt in 1 2 3 4 5; do
    rm -f "$dir/current.json"
    if etag=$(aws s3api get-object --region "$CRABBOX_CACHE_REGION" --bucket "$CRABBOX_CACHE_BUCKET" --key "$key" \
      --query ETag --output text "$dir/current.json" 2>"$dir/err"); then
      current=$(cat "$dir/current.json")
      cond=(--if-match "$etag")
    elif grep -q -E 'NoSuchKey|Not Found|404' "$dir/err"; then
      current="" cond=(--if-none-match '*')
    else
      cat "$dir/err" >&2
      rm -rf "$dir"
      return 1
    fi
    if cache_is_older "$commit" "$(json_field "$current" commit)"; then
      echo "latest.json already names $(json_field "$current" prefix), built from a newer commit; leaving it"
      rm -rf "$dir"
      return 2
    fi
    if aws s3api put-object --region "$CRABBOX_CACHE_REGION" --bucket "$CRABBOX_CACHE_BUCKET" --key "$key" \
      --body "$dir/new.json" --content-type application/json "${cond[@]}" >/dev/null 2>"$dir/err"; then
      rm -rf "$dir"
      return 0
    fi
    # 412: latest.json changed since it was read. 409: another write to it was in flight. Read again.
    grep -q -E 'PreconditionFailed|ConditionalRequestConflict' "$dir/err" || { cat "$dir/err" >&2; rm -rf "$dir"; return 1; }
    echo "latest.json changed while this refresh was publishing (attempt $attempt); reading it again"
  done
  rm -rf "$dir"
  echo "latest.json kept changing; gave up publishing" >&2
  return 1
}

# latest_entry <prefix> <commit> <cold_built_at>: the one-line latest.json for a cache built from this
# checkout (the keys read rust-toolchain.toml and Cargo.lock in the current directory).
# cold_built_at is when the chain of caches this one was built on started from an empty target/:
# ci-cache.sh builds on the previous cache and starts cold again when that is a week old, so units
# nothing addresses any more do not pile up.
latest_entry() {
  printf '{"prefix":"%s","commit":"%s","rust_key":"%s","private_git_key":"%s","cargo_lock_key":"%s","cold_built_at":"%s"}\n' \
    "$1" "$2" "$(rust_key)" "$(private_git_key)" "$(cargo_lock_key)" "$3"
}

# prune_old_caches: delete every cache but the two newest by name, for boxes restoring right now,
# and always the one latest.json names, which another refresh may have written since: it is read
# again here rather than assumed. Prints what latest.json names.
prune_old_caches() {
  local current old id s3=s3://$CRABBOX_CACHE_BUCKET/$CRABBOX_CACHE_ROOT
  current=$(json_field "$(cache_latest)" prefix)
  if [ -z "$current" ]; then
    echo "could not read latest.json; deleting no old cache" >&2
    return 0
  fi
  old=$(aws s3 ls --region "$CRABBOX_CACHE_REGION" "$s3/" | sed -n 's#^ *PRE \(.*\)/$#\1#p' |
    cache_ids_to_prune "${current#"$CRABBOX_CACHE_ROOT"/}")
  for id in $old; do
    echo "deleting old cache $CRABBOX_CACHE_ROOT/$id" >&2
    aws s3 rm --region "$CRABBOX_CACHE_REGION" --recursive --quiet "$s3/$id/"
  done
  echo "$current"
}

# cache_ids_to_prune <keep> < cache ids, one per line: the ids to delete. Everything but the two
# newest by name (the ids start with a UTC timestamp), and never <keep>, the cache latest.json names,
# however old it is.
cache_ids_to_prune() {
  local keep=$1
  sort | sed -e '$d' | sed -e '$d' | { grep -v -x -F -e "$keep" || true; }
}

# --- The Airhouse images archive (prefetch-images.sh, "THE ARCHIVE"; images-archive.sh builds it) ---

# images_archive_key: the object's key, a plain object directly under the cache root. Run from the repo root.
images_archive_key() { printf '%s/images-%s.tar.zst' "$CRABBOX_CACHE_ROOT" "$(scripts/crabbox/prefetch-images.sh key)"; }

images_archive_exists() {
  aws s3api head-object --region "$CRABBOX_CACHE_REGION" --bucket "$CRABBOX_CACHE_BUCKET" --key "$1" >/dev/null 2>&1
}

# images_names_to_prune <current object name> < `aws s3 ls` lines: the archives to delete. Everything but the
# three newest by upload time, and never the current one, however old it is. Lines of other kinds (the cache
# directories, latest.json) are never matched.
images_names_to_prune() {
  local keep=$1
  sed -n 's#^\([0-9-]* [0-9:]*\) *[0-9][0-9]* \(images-[0-9a-f]*\.tar\.zst\)$#\1 \2#p' |
    sort -r | sed '1,3d' | cut -d' ' -f3 | { grep -v -x -F -e "$keep" || true; }
}

# prune_old_images <current object name>: delete the archives images_names_to_prune names.
prune_old_images() {
  local old name s3=s3://$CRABBOX_CACHE_BUCKET/$CRABBOX_CACHE_ROOT
  old=$(aws s3 ls --region "$CRABBOX_CACHE_REGION" "$s3/" | images_names_to_prune "$1")
  for name in $old; do
    echo "deleting old images archive $CRABBOX_CACHE_ROOT/$name" >&2
    aws s3 rm --region "$CRABBOX_CACHE_REGION" --quiet "$s3/$name"
  done
}

# prepare_urls <cache prefix, or empty>: the arguments up.sh gives prepare-workdir.sh, one per line: the three
# cache URLs when there is a cache, and with OXY_BOX_AIRHOUSE=1 also `--images <url>` when the archive for this
# tree's key exists. Without --airhouse nothing more is asked of S3 and nothing more is signed. The URLs are
# valid for 15 minutes and travel only in that unrecorded run (up.sh).
prepare_urls() {
  local prefix=${1:-} archive key url
  if [ -n "$prefix" ]; then
    for archive in $CRABBOX_CACHE_ARCHIVES; do
      scripts/crabbox/presign.py GET "$CRABBOX_CACHE_BUCKET" "$prefix/$archive.tar.zst" --expires 900
    done
  fi
  if [ "${OXY_BOX_AIRHOUSE:-0}" = 1 ] && [ "${CRABBOX_CACHE:-}" != none ]; then
    key=$(images_archive_key) || return 0
    # Sign first and print the pair only when both worked: a bare --images would abort prepare-workdir.sh.
    if images_archive_exists "$key" && url=$(scripts/crabbox/presign.py GET "$CRABBOX_CACHE_BUCKET" "$key" --expires 900); then
      echo --images
      echo "$url"
    else
      echo "NOTE: no archive of the Airhouse images in the bucket for this tree ($key); the box will pull them (or the archive could not be signed)" >&2
    fi
  fi
}
