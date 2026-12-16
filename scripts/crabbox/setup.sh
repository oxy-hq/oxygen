#!/usr/bin/env bash
# Runs on the laptop. Sets it up for Crabbox, once, and says exactly what is still missing:
#
#   scripts/crabbox/setup.sh                    install what is missing, fix what it can, open the sign-ins
#   scripts/crabbox/setup.sh --check            change nothing, open nothing; exit 1 when something is missing
#   scripts/crabbox/setup.sh --profile <name>   use this AWS profile instead of finding one
#   scripts/crabbox/setup.sh --yes              answer yes to its questions (switching your tailnet)
#
# Five steps, in order. Each first proves it can reach what it talks to, then checks, then fixes, then
# checks again, and the run stops at the first step that is still not right: every later step needs it,
# and would only fail less clearly.
#
#   1 tools        crabbox, rsync 3, the AWS CLI v2, git, python3 (Homebrew installs them on macOS)
#   2 network      Tailscale, signed in to the company's private network (Headscale)
#   3 aws          a profile that reaches the oxy-playground account, signed in, allowed what up.sh does
#   4 coordinator  the crabbox config only you can read, signed in to the team's coordinator
#   5 doctor       `crabbox doctor` with that profile
#
# THE AWS PROFILE IS FOUND BY THE ACCOUNT IT REACHES, NOT BY ITS NAME. People call it oxy-playground,
# playground, AdministratorAccess-618867225814 and more. Every profile whose sso_account_id (or role_arn)
# is that account is a candidate, and one already signed in wins. Only when none exists is one written,
# as oxy-playground. The other scripts take any name through AWS_PROFILE; the last line says which.
#
# Sign-ins (AWS SSO, Tailscale, the coordinator's GitHub login) open the browser, so they run only when
# stdin is a terminal. Run by an agent, the script still installs and fixes what needs no browser, then
# names the sign-in left for the person.
#
# Written for macOS's bash 3.2: a new laptop has no other bash yet. Values come from lib.sh, the same ones
# up.sh uses, so this checks what a lease will actually need. Tests: setup.test.sh.
set -euo pipefail
cd "$(dirname "$0")/../.."
if [ "${CLAUDE_CODE_REMOTE:-}" = true ]; then
  echo "This is a Claude Code cloud session: run scripts/crabbox/cloud-session.sh instead. It sets up a session the" >&2
  echo "way this sets up a laptop, from the variables scripts/crabbox/cloud-env.sh copies on a laptop." >&2
  exit 2
fi
here=scripts/crabbox
# shellcheck source=scripts/crabbox/lib.sh
. "$here/lib.sh"

# The release cloud-session.sh pins (with its sha256) is the oldest one these scripts are tested with.
CRABBOX_MIN_VERSION=$(sed -n 's/^CRABBOX_VERSION=//p' "$here/cloud-session.sh" | head -1)
CRABBOX_MIN_VERSION=${CRABBOX_MIN_VERSION:-0.85.1}
TAILSCALE_MIN_VERSION=1.104.4
COORDINATOR_URL=${CRABBOX_COORDINATOR_URL:-https://crabbox.ops.oxy.tech}
# The oxy-playground account, as IAM Identity Center serves it (README, "Set up once").
PLAYGROUND_ACCOUNT=618867225814
SSO_START_URL=https://oxy-tech.awsapps.com/start
SSO_REGION=us-west-2
SSO_ROLE=AdministratorAccess
NEW_PROFILE=oxy-playground
TAILSCALE_APP=${CRABBOX_SETUP_TAILSCALE_APP:-/Applications/Tailscale.app/Contents/MacOS/Tailscale}
COORDINATOR_LOGIN=${CRABBOX_SETUP_COORDINATOR_LOGIN:-$here/coordinator-login.sh}

# Through $here, not $0: the cd above makes a relative $0 (./setup.sh, run from scripts/crabbox) point nowhere.
usage() { sed -n '2,8p' "$here/setup.sh" | sed 's/^# \{0,1\}//'; }
check_only=0 assume_yes=0 profile_arg=
while [ $# -gt 0 ]; do
  case $1 in
    --check) check_only=1 ;;
    --yes) assume_yes=1 ;;
    --profile)
      [ $# -ge 2 ] && [ -n "$2" ] || { echo "--profile needs a name" >&2; usage >&2; exit 2; }
      profile_arg=$2
      shift
      ;;
    -h | --help) usage; exit 0 ;;
    *) echo "unknown argument: $1" >&2; usage >&2; exit 2 ;;
  esac
  shift
done
if [ -n "${CRABBOX_SETUP_INTERACTIVE:-}" ]; then interactive=$CRABBOX_SETUP_INTERACTIVE
elif [ -t 0 ]; then interactive=1
else interactive=0; fi

step=0 step_name=
begin() { step=$((step + 1)) step_name=$1; printf '\n[%s/5] %s\n' "$step" "$1"; }
ok() { printf '  ok     %s\n' "$*"; }
fixed() { printf '  fixed  %s\n' "$*"; }
doing() { printf '  ...    %s\n' "$*"; }
# stop <what is wrong> [<what to do>...]: the end of the run.
stop() {
  printf '  FAIL   %s\n' "$1" >&2
  shift
  for line in "$@"; do printf '         %s\n' "$line" >&2; done
  printf '\nStopped at step %s (%s). Fix that, then run scripts/crabbox/setup.sh again.\n' "$step" "$step_name" >&2
  exit 1
}
# May this run change things? Says why not, and stops, when it may not.
may_fix() { # <what it would do>
  [ "$check_only" = 0 ] || stop "$1 (not done: --check changes nothing)" "Run scripts/crabbox/setup.sh without --check."
}
# May this run do what only a person can finish (a sign-in in the browser, a password)? Only with a
# terminal and without --check. Either way the message says what it needs ("needs your browser" or
# "needs your password"): the skill has agents hand exactly those to the person.
may_sign_in() { # <what is missing> <the command the person runs> [<what it needs>, default: your browser]
  local needs=${3:-your browser}
  [ "$check_only" = 0 ] || stop "$1: needs $needs (not done: --check changes nothing)" \
    "Run it yourself in a terminal: scripts/crabbox/setup.sh (or just: $2)"
  [ "$interactive" = 1 ] || stop "$1: needs $needs, and this run has no terminal" \
    "Run it yourself in a terminal: scripts/crabbox/setup.sh (or just: $2)"
}
confirm() { # <question>
  [ "$assume_yes" = 1 ] && return 0
  [ "$interactive" = 1 ] || return 1
  local answer
  printf '  ?      %s [y/N] ' "$1"
  read -r answer || return 1
  case $answer in y | Y | yes | YES) return 0 ;; *) return 1 ;; esac
}
# reach <url> <what it is>: any HTTP answer counts, a 404 included. Only no answer (DNS, refused, TLS,
# timeout) stops the run, because then nothing after it can work and its own error would mislead.
reach() {
  if curl -sS -o /dev/null --max-time 10 "$1" 2>/dev/null; then
    ok "reaches $2 ($1)"
  else
    stop "cannot reach $2 at $1" "Check this laptop's internet connection, VPN or proxy, then run again."
  fi
}
# version_ge <have> <want>: numeric, dot by dot; a suffix such as -t495fc46e0 is ignored.
version_ge() {
  local have=$1 want=$2 h w i
  for i in 1 2 3; do
    h=$(printf '%s' "$have" | cut -d. -f"$i"); h=${h%%[!0-9]*}; h=${h:-0}
    w=$(printf '%s' "$want" | cut -d. -f"$i"); w=${w%%[!0-9]*}; w=${w:-0}
    [ "$h" -gt "$w" ] && return 0
    [ "$h" -lt "$w" ] && return 1
  done
  return 0
}
first_line() { printf '%s\n' "$1" | sed -n '/./{p;q;}'; }

# ─── 1 tools ───────────────────────────────────────────────────────────────────────────────────────────
begin tools
os=$(uname -s)
missing=()
tool_ok() { # <command>: present and runs
  case $1 in
    crabbox) command -v crabbox >/dev/null 2>&1 && crabbox --version >/dev/null 2>&1 ;;
    # grep reads a here-string, not a pipe: with pipefail, grep -q quitting early can fail the pipe.
    rsync) grep -q 'version 3\.' <<<"$(rsync --version 2>/dev/null | head -1)" ;;
    aws) grep -q '^aws-cli/2\.' <<<"$(aws --version 2>&1)" ;;
    git) git --version >/dev/null 2>&1 ;;
    python3) python3 -c 'pass' >/dev/null 2>&1 ;;
  esac
}
formula() { case $1 in crabbox) echo openclaw/tap/crabbox ;; aws) echo awscli ;; python3) echo python ;; *) echo "$1" ;; esac; }
for t in crabbox rsync aws git python3; do
  if tool_ok "$t"; then ok "$t"; else missing+=("$t"); fi
done
if [ "${#missing[@]}" -gt 0 ]; then
  if [ "$os" != Darwin ]; then
    stop "missing or too old: ${missing[*]}" "Install them with your package manager: rsync 3, the AWS CLI v2, git, python3," \
      "and crabbox from https://github.com/openclaw/crabbox/releases (scripts/crabbox/README.md, \"Set up once\")."
  fi
  command -v brew >/dev/null 2>&1 || stop "missing: ${missing[*]}, and Homebrew, which installs them" \
    "Install Homebrew from https://brew.sh, then run this again."
  formulas=()
  for t in "${missing[@]}"; do formulas+=("$(formula "$t")"); done
  may_fix "install ${formulas[*]}"
  reach https://formulae.brew.sh "Homebrew"
  reach https://ghcr.io "Homebrew's package store"
  doing "brew install ${formulas[*]}"
  brew install "${formulas[@]}" || stop "brew install ${formulas[*]} failed" "Read brew's error above."
  for t in "${missing[@]}"; do
    tool_ok "$t" || stop "$t still does not run after brew installed it" \
      "Is $(brew --prefix)/bin early in your PATH? (\`which -a $t\`; macOS ships an rsync 2.6 in /usr/bin)"
    fixed "$t"
  done
fi
have=$(crabbox --version 2>/dev/null | head -1)
if ! version_ge "$have" "$CRABBOX_MIN_VERSION"; then
  may_fix "upgrade crabbox $have to $CRABBOX_MIN_VERSION or newer"
  command -v brew >/dev/null 2>&1 || stop "crabbox $have is older than $CRABBOX_MIN_VERSION" "Install a newer release."
  doing "brew upgrade openclaw/tap/crabbox"
  brew upgrade openclaw/tap/crabbox || stop "brew upgrade openclaw/tap/crabbox failed" "Read brew's error above."
  have=$(crabbox --version 2>/dev/null | head -1)
  version_ge "$have" "$CRABBOX_MIN_VERSION" || stop "crabbox is still $have, older than $CRABBOX_MIN_VERSION"
  fixed "crabbox $have"
fi
ok "crabbox $have (needs $CRABBOX_MIN_VERSION or newer)"

# ─── 2 network ─────────────────────────────────────────────────────────────────────────────────────────
begin "private network (Tailscale)"
if ! command -v tailscale >/dev/null 2>&1; then
  if [ "$os" = Darwin ] && [ ! -x "$TAILSCALE_APP" ]; then
    may_sign_in "the Tailscale app is not installed" "brew install --cask tailscale-app (or https://tailscale.com/download)" \
      "your password"
    reach https://formulae.brew.sh "Homebrew"
    doing "brew install --cask tailscale-app (it may ask for your password)"
    brew install --cask tailscale-app || stop "brew install --cask tailscale-app failed" "Read brew's error above."
    open -a Tailscale 2>/dev/null || true
    stop "Tailscale is installed. Open it, allow its VPN configuration when macOS asks, then run this again."
  fi
  if [ "$os" = Darwin ]; then
    # The app's binary is its CLI too. A wrapper in Homebrew's bin (which you can write without sudo) puts it
    # on PATH as `tailscale`, which lib.sh and up.sh call. The same as Tailscale's documented alias, for scripts.
    may_fix "put the Tailscale app's CLI on PATH as tailscale"
    # || so a Mac without Homebrew reaches the stop below, not a silent exit from set -e.
    bin=$(brew --prefix 2>/dev/null || echo /no-homebrew)/bin
    [ -d "$bin" ] && [ -w "$bin" ] || stop "the Tailscale app has no \`tailscale\` command on PATH" \
      "Tailscale menu > Settings > \"Install CLI\", or: alias tailscale=$TAILSCALE_APP"
    printf '#!/bin/sh\nexec "%s" "$@"\n' "$TAILSCALE_APP" >"$bin/tailscale"
    chmod 0755 "$bin/tailscale"
    fixed "tailscale -> $TAILSCALE_APP ($bin/tailscale)"
    command -v tailscale >/dev/null 2>&1 || stop "$bin is not on your PATH, so \`tailscale\` is still not found" \
      "Add it to your shell's startup file: eval \"\$(brew shellenv)\""
  else
    stop "tailscale is not installed" "Install it: https://tailscale.com/download/linux"
  fi
fi
ts_version=$(tailscale version 2>/dev/null | head -1)
version_ge "$ts_version" "$TAILSCALE_MIN_VERSION" ||
  stop "Tailscale $ts_version is older than $TAILSCALE_MIN_VERSION" "Update the Tailscale app (or: brew upgrade --cask tailscale-app)."
ok "tailscale $ts_version"
reach "$CRABBOX_CONTROL_URL/health" "the private network's control server"
# BackendState and this device's name: "Running <name>" or "<state> -".
ts_state() {
  tailscale status --json 2>/dev/null | python3 -c '
import json, sys
try:
    s = json.load(sys.stdin)
except ValueError:
    print("NoState -"); sys.exit(0)
print(s.get("BackendState") or "NoState", (s.get("Self") or {}).get("DNSName") or "-")' 2>/dev/null || echo "NoState -"
}
on_private_network() { case $(ts_state) in "Running "*".$CRABBOX_TAILNET_DOMAIN.") return 0 ;; *) return 1 ;; esac; }
if on_private_network; then
  ok "signed in as $(ts_state | cut -d' ' -f2)"
else
  # shellcheck disable=SC2046  # two words by design: the state and the device's name
  set -- $(ts_state)
  login="tailscale login --login-server $CRABBOX_CONTROL_URL"
  if [ "$1" = Running ]; then
    may_sign_in "this laptop is on another tailnet ($2), not the company's" "$login"
    confirm "Switch Tailscale to the company's network? Your other one stays (tailscale switch --list)." ||
      stop "left Tailscale on $2" "Boxes are reachable only on the company's network: $login"
  else
    may_sign_in "Tailscale is not signed in to the company's network (state: $1)" "$login"
  fi
  doing "$login (sign in with your oxy.tech Google account in the browser)"
  tailscale login --login-server "$CRABBOX_CONTROL_URL" || stop "tailscale login failed" "Read its error above."
  on_private_network || stop "Tailscale is still not on the company's network (now: $(ts_state))"
  fixed "signed in as $(ts_state | cut -d' ' -f2)"
fi

# ─── 3 aws ─────────────────────────────────────────────────────────────────────────────────────────────
begin "AWS (the oxy-playground account, $PLAYGROUND_ACCOUNT)"
reach "https://sts.$SSO_REGION.amazonaws.com" "AWS"
reach "$SSO_START_URL" "the AWS sign-in portal"
profiles=$(aws configure list-profiles 2>/dev/null || true)
has_profile() { grep -qxF "$1" <<<"$profiles"; }
# The account a profile is configured for, from its config alone: no network, no sign-in.
configured_account() {
  local a
  a=$(aws configure get sso_account_id --profile "$1" 2>/dev/null || true)
  [ -n "$a" ] || a=$(aws configure get role_arn --profile "$1" 2>/dev/null | cut -d: -f5 || true)
  printf '%s' "$a"
}
# sts_lookup <profile>: the account the profile's credentials reach right now into $sts_account, empty when
# they reach none (not signed in, expired), with AWS's error in $sts_err. Sets globals, so never call it
# inside $(...).
sts_account='' sts_err=''
sts_lookup() {
  local out
  sts_account='' sts_err=''
  if out=$(aws sts get-caller-identity --profile "$1" --query Account --output text 2>&1); then
    sts_account=$out
  else
    sts_err=$(first_line "$out")
  fi
}
profile=${profile_arg:-${AWS_PROFILE:-}}
profile_from=AWS_PROFILE
[ -z "$profile_arg" ] || profile_from=--profile
if [ -n "$profile" ]; then
  has_profile "$profile" || stop "no AWS profile named $profile (from $profile_from)" \
    "Profiles here: $(printf '%s' "$profiles" | tr '\n' ' ')" "Unset AWS_PROFILE or pass --profile <one of them>; with neither, this finds one."
  ok "profile $profile (from $profile_from)"
else
  candidates=()
  for p in $profiles; do
    [ "$(configured_account "$p")" = "$PLAYGROUND_ACCOUNT" ] && candidates+=("$p")
  done
  for p in ${candidates[@]+"${candidates[@]}"}; do
    sts_lookup "$p"
    if [ "$sts_account" = "$PLAYGROUND_ACCOUNT" ]; then profile=$p; break; fi
  done
  [ -n "$profile" ] || [ "${#candidates[@]}" = 0 ] || profile=${candidates[0]}
  if [ -n "$profile" ]; then
    ok "profile $profile reaches $PLAYGROUND_ACCOUNT (found by its account${candidates[1]+; others: ${candidates[*]}})"
  else
    may_fix "no AWS profile for account $PLAYGROUND_ACCOUNT: write one named $NEW_PROFILE"
    has_profile "$NEW_PROFILE" && stop "a profile named $NEW_PROFILE exists but is for account $(configured_account "$NEW_PROFILE")" \
      "Point it at $PLAYGROUND_ACCOUNT, or pass --profile <the profile you use for it>."
    aws configure set sso_start_url "$SSO_START_URL" --profile "$NEW_PROFILE"
    aws configure set sso_region "$SSO_REGION" --profile "$NEW_PROFILE"
    aws configure set sso_account_id "$PLAYGROUND_ACCOUNT" --profile "$NEW_PROFILE"
    aws configure set sso_role_name "$SSO_ROLE" --profile "$NEW_PROFILE"
    aws configure set region "$CRABBOX_CACHE_REGION" --profile "$NEW_PROFILE"
    profile=$NEW_PROFILE
    fixed "wrote profile $profile ($SSO_ROLE in $PLAYGROUND_ACCOUNT, $SSO_START_URL)"
  fi
fi
sts_lookup "$profile"
if [ -z "$sts_account" ]; then
  may_sign_in "profile $profile is not signed in (${sts_err:-no answer})" "aws sso login --profile $profile"
  doing "aws sso login --profile $profile (approve it in the browser)"
  aws sso login --profile "$profile" || stop "aws sso login --profile $profile failed" "Read its error above."
  sts_lookup "$profile"
  [ -n "$sts_account" ] || stop "profile $profile still answers: ${sts_err:-nothing}"
  fixed "signed in"
fi
account=$sts_account
[ "$account" = "$PLAYGROUND_ACCOUNT" ] || stop "profile $profile reaches account $account, not oxy-playground ($PLAYGROUND_ACCOUNT)" \
  "Pass --profile <the profile for $PLAYGROUND_ACCOUNT>, or unset AWS_PROFILE and let this find it."
ok "signed in to $account"
export AWS_PROFILE=$profile
# What up.sh does with the account, read-only and printing nothing secret: list boxes in Singapore, read
# the build cache's index, and read the private-network key's name (not its value).
allowed() { # <what> <aws args...>
  local what=$1 out
  shift
  out=$(aws "$@" 2>&1 >/dev/null) || stop "profile $profile may not $what" "$(first_line "$out")" \
    "up.sh needs it. Is this profile's role $SSO_ROLE? (aws configure get sso_role_name --profile $profile)"
  ok "may $what"
}
allowed "list boxes in $CRABBOX_REGION" ec2 describe-instances --region "$CRABBOX_REGION" --max-items 1
allowed "read the build cache" s3api head-object --region "$CRABBOX_CACHE_REGION" --bucket "$CRABBOX_CACHE_BUCKET" \
  --key "$CRABBOX_CACHE_ROOT/latest.json"
allowed "read the boxes' network key" ssm get-parameter --region "$CRABBOX_CACHE_REGION" --name "$CRABBOX_TAILNET_KEY_PARAM" \
  --query Parameter.Name --output text

# ─── 4 coordinator ─────────────────────────────────────────────────────────────────────────────────────
begin "Crabbox config and coordinator"
cfg=$(crabbox config path 2>/dev/null || true)
if [ -n "$cfg" ] && [ -f "$cfg" ]; then
  mode=$(python3 -c 'import os, sys; print(oct(os.stat(sys.argv[1]).st_mode & 0o777)[2:])' "$cfg")
  if [ "$mode" != 600 ]; then
    may_fix "$cfg is mode $mode; crabbox doctor wants 600 (it holds your coordinator token)"
    chmod 600 "$cfg"
    fixed "$cfg is mode 600"
  else
    ok "$cfg is mode 600"
  fi
fi
reach "$COORDINATOR_URL" "the Crabbox coordinator"
who=$(crabbox whoami 2>&1 || true)
case $who in
  *" org=oxy-hq"*) ok "signed in: $(first_line "$who")" ;;
  *)
    may_sign_in "not signed in to the coordinator ($(first_line "$who"))" "$COORDINATOR_LOGIN"
    doing "$COORDINATOR_LOGIN (GitHub, as an oxy-hq member)"
    "$COORDINATOR_LOGIN" || stop "coordinator sign-in failed" "Read its error above."
    who=$(crabbox whoami 2>&1 || true)
    case $who in *" org=oxy-hq"*) fixed "signed in: $(first_line "$who")" ;; *) stop "still not signed in: $(first_line "$who")" ;; esac
    ;;
esac
# coordinator-login.sh sets this, and a crabbox login run by hand undoes it (its comment says why it matters).
if ! grep -q 'mode=registered' <<<"$(crabbox config show 2>/dev/null)"; then
  may_fix "the coordinator mode is not 'registered'"
  crabbox config set-broker --url "$COORDINATOR_URL" --mode registered >/dev/null
  fixed "coordinator mode registered"
fi

# ─── 5 doctor ──────────────────────────────────────────────────────────────────────────────────────────
begin "crabbox doctor"
report=$(crabbox doctor 2>&1 || true)
failed=$(printf '%s\n' "$report" | grep '^failed' || true)
[ -z "$failed" ] || stop "crabbox doctor found problems:" "$failed"
ok "no problems"

cat <<EOF

Ready. Every Crabbox command needs this profile; put it in your shell's startup file (~/.zshrc):
  export AWS_PROFILE=$profile
Then: scripts/crabbox/up.sh <your-name>-<branch>
EOF
