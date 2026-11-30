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
