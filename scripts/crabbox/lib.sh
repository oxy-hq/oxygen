# shellcheck shell=bash
# Sourced by up.sh and refresh-cache.sh on the laptop. Run from the repo root.

CRABBOX_REGION=us-west-2
# The build cache: three archives per cache under oxygen-internal/<id>/, and oxygen-internal/latest.json
# naming the newest. The bucket is terraform-managed (infrastructure repo,
# oxy-workload/618867225814/us-west-2/oxy-playground/crabbox-cache.tf).
CRABBOX_CACHE_BUCKET=${CRABBOX_CACHE_BUCKET:-oxy-playground-crabbox-cache}
CRABBOX_CACHE_ROOT=oxygen-internal
# shellcheck disable=SC2034  # read by the scripts that source this file
CRABBOX_CACHE_ARCHIVES="target-build target-incremental cargo-home"

# The most Crabbox boxes that may run in the account at once. up.sh refuses to lease one more.
# The check runs on the laptop, so a bare `crabbox warmup` is not held to it, and two up.sh started in
# the same second can both pass. What AWS itself enforces is the account's on-demand vCPU quota (64,
# room for seven 8 vCPU boxes). See "Limits on boxes and cost" in the skill.
CRABBOX_MAX_BOXES=${CRABBOX_MAX_BOXES:-4}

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
  aws ssm get-parameter --region "$CRABBOX_REGION" --name "$CRABBOX_TAILNET_KEY_PARAM" --with-decryption \
    --query Parameter.Value --output text
}

# Where a new box may launch, in order, like CI's arm64 fleet (infrastructure repo,
# terraform-runs-on/runs-on.tf): Graviton5 only, the types with local NVMe (the build directory needs it)
# and at least 32 GiB of memory (c9gd.2xlarge's 16 GiB is too little, as CI found), across every public
# subnet of the playground VPC. c9gd.4xlarge first (16 vCPU, 32 GiB, 950 GB, about $0.85 an hour): the
# shared rjust box is CPU-bound, and on 2026-12-03 builds waited 2 to 8.5 minutes for one of an
# m9gd.2xlarge's 2 slots with 4 to 5 agents; it runs 3 (shared-box.sh, "BUILD SLOTS"). m9gd.2xlarge after
# (8 vCPU, 32 GiB, about $0.52), r9gd.2xlarge last (64 GiB). On 2026-12-02 us-west-2a once had no m9gd
# capacity while us-west-2b had it at once.
CRABBOX_SERVER_TYPES=${CRABBOX_SERVER_TYPES:-c9gd.4xlarge m9gd.2xlarge r9gd.2xlarge}
CRABBOX_SUBNETS=${CRABBOX_SUBNETS:-subnet-0cfb1e8258278b5ab subnet-06ed29145e0c91791 subnet-0ebeb41b0dea0d395} # us-west-2a, 2b, 2c

# lease_box <slug>: crabbox warmup (with --ttl $CRABBOX_LEASE_TTL when set; Crabbox caps it at
# $CRABBOX_MAX_TTL, 4h unless raised, 24h at most), trying each type in each subnet until one launches. Only a capacity
# answer (the errors Crabbox itself treats as retryable for capacity) moves on; any other failure stops.
lease_box() {
  local slug=$1 type subnet out rc
  out=$(mktemp "${TMPDIR:-/tmp}/crabbox-warmup.XXXXXX")
  for type in $CRABBOX_SERVER_TYPES; do
    for subnet in $CRABBOX_SUBNETS; do
      echo "leasing $type in $subnet"
      rc=0
      CRABBOX_AWS_SUBNET_ID=$subnet crabbox warmup --provider aws --slug "$slug" --type "$type" ${CRABBOX_LEASE_TTL:+--ttl "$CRABBOX_LEASE_TTL"} 2>&1 | tee "$out" || rc=$?
      if [ "$rc" = 0 ]; then
        rm -f "$out"
        return 0
      fi
      if ! grep -q -E 'InsufficientInstanceCapacity|UnfulfillableCapacity|Unsupported' "$out"; then
        rm -f "$out"
        return "$rc"
      fi
      echo "no $type capacity there; trying the next place"
    done
  done
  rm -f "$out"
  echo "no capacity for $CRABBOX_SERVER_TYPES in any of $CRABBOX_SUBNETS" >&2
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
cache_latest() { aws s3 cp --region "$CRABBOX_REGION" "s3://$CRABBOX_CACHE_BUCKET/$CRABBOX_CACHE_ROOT/latest.json" - 2>/dev/null || true; }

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
    if etag=$(aws s3api get-object --region "$CRABBOX_REGION" --bucket "$CRABBOX_CACHE_BUCKET" --key "$key" \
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
    if aws s3api put-object --region "$CRABBOX_REGION" --bucket "$CRABBOX_CACHE_BUCKET" --key "$key" \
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
  old=$(aws s3 ls --region "$CRABBOX_REGION" "$s3/" | sed -n 's#^ *PRE \(.*\)/$#\1#p' |
    cache_ids_to_prune "${current#"$CRABBOX_CACHE_ROOT"/}")
  for id in $old; do
    echo "deleting old cache $CRABBOX_CACHE_ROOT/$id" >&2
    aws s3 rm --region "$CRABBOX_REGION" --recursive --quiet "$s3/$id/"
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
