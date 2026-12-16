#!/usr/bin/env bash
# Runs on the laptop and touches nothing outside a temp directory: scripts/crabbox/setup.test.sh
#
# Tests setup.sh against a pretend laptop. uname, brew, crabbox, tailscale, aws, curl, rsync and open are
# stubs on PATH that keep their state in files under $S, so each scenario starts from a known laptop and
# can read back what setup.sh changed. Every stub logs its arguments to $S/calls.
set -euo pipefail
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)
work=$(mktemp -d "${TMPDIR:-/tmp}/setup-test.XXXXXX")
trap 'rm -rf "$work"' EXIT
fails=0
check() { # <name> <expected> <actual>
  if [ "$2" = "$3" ]; then echo "ok   $1"; else echo "FAIL $1: expected [$2], got [$3]"; fails=$((fails + 1)); fi
}
has() { # <name> <file> <text>
  if grep -qF -- "$3" "$2"; then echo "ok   $1"; else echo "FAIL $1: [$3] not in $2:"; sed 's/^/     /' "$2"; fails=$((fails + 1)); fi
}
lacks() { # <name> <file> <text>
  if grep -qF -- "$3" "$2"; then echo "FAIL $1: [$3] found in $2"; fails=$((fails + 1)); else echo "ok   $1"; fi
}

# The repo as setup.sh sees it: its own scripts, nothing else.
repo=$work/repo
mkdir -p "$repo/scripts/crabbox"
cp "$here/setup.sh" "$here/lib.sh" "$here/cloud-session.sh" "$repo/scripts/crabbox/"

stubs=$work/stubs
mkdir -p "$stubs"
stub() { cat >"$stubs/$1"; chmod +x "$stubs/$1"; }
stub uname <<'EOF'
#!/bin/bash
cat "$S/os"
EOF
stub curl <<'EOF'
#!/bin/bash
echo "curl $*" >>"$S/calls"
url=${*: -1}
while read -r bad; do [ -n "$bad" ] && case $url in "$bad"*) exit 6 ;; esac; done <"$S/unreachable"
exit 0
EOF
stub rsync <<'EOF'
#!/bin/bash
echo "rsync  version $(cat "$S/rsync_version")  protocol version 31"
EOF
stub open <<'EOF'
#!/bin/bash
echo "open $*" >>"$S/calls"
EOF
stub brew <<'EOF'
#!/bin/bash
echo "brew $*" >>"$S/calls"
case $1 in
  --prefix) echo "$S/brew" ;;
  install | upgrade)
    shift
    [ "${1:-}" = --cask ] && { touch "$S/tailscale_app"; exit 0; }
    for f in "$@"; do
      case $f in
        openclaw/tap/crabbox) ln -sf "$STUBS/crabbox.real" "$S/bin/crabbox"; echo 0.86.0 >"$S/crabbox_version" ;;
        awscli) ln -sf "$STUBS/aws.real" "$S/bin/aws" ;;
        rsync) echo 3.4.1 >"$S/rsync_version" ;;
      esac
    done
    ;;
esac
EOF
stub crabbox.real <<'EOF'
#!/bin/bash
echo "crabbox $*" >>"$S/calls"
case "$1 ${2:-}" in
  "--version "*) cat "$S/crabbox_version" ;;
  "config path") echo "$S/crabbox.yaml" ;;
  "config show") if [ -f "$S/registered" ]; then echo "broker=https://c mode=registered"; else echo "broker=https://c mode=managed"; fi ;;
  "config set-broker") touch "$S/registered" ;;
  "whoami "*)
    [ -f "$S/coordinator" ] || { echo "not signed in to a coordinator"; exit 1; }
    echo "user=github:1 org=oxy-hq auth=github broker=https://c" ;;
  "doctor "*) cat "$S/doctor"; ! grep -q '^failed' "$S/doctor" ;;
esac
EOF
stub tailscale <<'EOF'
#!/bin/bash
echo "tailscale $*" >>"$S/calls"
case $1 in
  version) cat "$S/ts_version" ;;
  status) cat "$S/ts_status" ;;
  login) printf '{"BackendState":"Running","Self":{"DNSName":"laptop.tailnet.oxy.tech."}}' >"$S/ts_status" ;;
esac
EOF
# aws: profiles are files $S/aws/<profile>.<key>; <profile>.signed_in marks a live SSO session; deny_<service>
# refuses that service.
stub aws.real <<'EOF'
#!/bin/bash
echo "aws $* [AWS_PROFILE=${AWS_PROFILE:-}]" >>"$S/calls"
d=$S/aws
profile=${AWS_PROFILE:-}
args=("$@")
for i in "${!args[@]}"; do [ "${args[$i]}" = --profile ] && profile=${args[$((i + 1))]}; done
case "$1 ${2:-}" in
  "--version ") echo "aws-cli/2.30.0 Python/3.13" ;;
  "configure list-profiles") cat "$d/profiles" 2>/dev/null ;;
  "configure get") cat "$d/$profile.$3" 2>/dev/null ;;
  "configure set")
    echo "$4" >"$d/$profile.$3"
    grep -qx "$profile" "$d/profiles" 2>/dev/null || echo "$profile" >>"$d/profiles" ;;
  "sts get-caller-identity")
    [ -f "$d/$profile.signed_in" ] || { echo "Error when retrieving token from sso: Token has expired and refresh failed" >&2; exit 255; }
    cat "$d/$profile.sso_account_id" ;;
  "sso login") touch "$d/$profile.signed_in" ;;
  *) [ -f "$d/deny_$1" ] && { echo "An error occurred (AccessDenied) when calling $1 as $profile" >&2; exit 254; }; exit 0 ;;
esac
EOF

# A laptop with everything in place: the playground profile is called playground-admin, and a signed-in
# profile for another account sits beside it.
scenario() { # <name>
  export S=$work/$1 STUBS=$stubs
  rm -rf "$S"
  mkdir -p "$S/bin" "$S/aws" "$S/brew/bin"
  for t in uname curl rsync open brew tailscale; do ln -s "$stubs/$t" "$S/bin/$t"; done
  ln -s "$stubs/crabbox.real" "$S/bin/crabbox"
  ln -s "$stubs/aws.real" "$S/bin/aws"
  for t in python3 git sed grep cut head tr cat chmod mktemp dirname touch ln rm mkdir awk; do ln -s "$(command -v "$t")" "$S/bin/$t"; done
  echo Darwin >"$S/os"
  : >"$S/unreachable"
  : >"$S/calls"
  echo 3.4.1 >"$S/rsync_version"
  echo 0.85.1 >"$S/crabbox_version"
  echo 1.106.4-t88274021a >"$S/ts_version"
  printf '{"BackendState":"Running","Self":{"DNSName":"laptop.tailnet.oxy.tech."}}' >"$S/ts_status"
  printf 'playground-admin\nprod\n' >"$S/aws/profiles"
  echo 618867225814 >"$S/aws/playground-admin.sso_account_id"
  echo 664267706513 >"$S/aws/prod.sso_account_id"
  touch "$S/aws/playground-admin.signed_in" "$S/aws/prod.signed_in" "$S/coordinator" "$S/registered"
  echo "broker: {}" >"$S/crabbox.yaml"
  chmod 600 "$S/crabbox.yaml"
  printf 'ok      config\nok      provider aws\n' >"$S/doctor"
}
run() { # [setup.sh args...]: prints the exit code; output in $S/out
  local rc=0
  # shellcheck disable=SC2086  # EXTRA_ENV is VAR=value words, or nothing
  (cd "$repo" && env -u AWS_PROFILE -u CLAUDE_CODE_REMOTE PATH="$S/bin:$S/brew/bin:/bin" \
    CRABBOX_SETUP_INTERACTIVE="${INTERACTIVE:-0}" CRABBOX_SETUP_TAILSCALE_APP="$S/tailscale_app" \
    CRABBOX_SETUP_COORDINATOR_LOGIN="$S/coordinator-login" ${EXTRA_ENV:-} \
    /usr/bin/env bash scripts/crabbox/setup.sh "$@" </dev/null >"$S/out" 2>&1) || rc=$?
  echo "$rc"
}
changes() { grep -E '^(brew (install|upgrade)|aws configure set|aws sso login|tailscale login|crabbox config set-broker|coordinator-login)' "$S/calls" || true; }
cat >"$stubs/coordinator-login" <<'EOF'
#!/bin/bash
echo "coordinator-login" >>"$S/calls"; touch "$S/coordinator" "$S/registered"
EOF
chmod +x "$stubs/coordinator-login"
login_stub() { ln -sf "$stubs/coordinator-login" "$S/coordinator-login"; }

scenario ready
login_stub
check "ready, --check: exit 0" 0 "$(run --check)"
has "ready: finds the profile by its account, whatever its name" "$S/out" "profile playground-admin reaches 618867225814"
has "ready: tells which profile to export" "$S/out" "export AWS_PROFILE=playground-admin"
check "ready: changes nothing" "" "$(changes)"
has "ready: checks it can reach the control server" "$S/calls" "curl -sS -o /dev/null --max-time 10 https://headscale.ops.oxy.tech/health"
has "ready: checks it may read the cache" "$S/calls" "aws s3api head-object"
lacks "ready: never reads the network key's value" "$S/calls" "--with-decryption"

scenario wrong-account
login_stub
check "AWS_PROFILE for another account: exit 1" 1 "$(EXTRA_ENV=AWS_PROFILE=prod run --check)"
has "wrong account: says which" "$S/out" "profile prod reaches account 664267706513, not oxy-playground"

scenario unknown-profile
check "--profile naming no profile: exit 1" 1 "$(run --check --profile nope)"
has "unknown profile: lists the ones there are" "$S/out" "playground-admin prod"

scenario second-candidate
login_stub
printf 'stale\nplayground-admin\nprod\n' >"$S/aws/profiles"
echo 618867225814 >"$S/aws/stale.sso_account_id"
check "two profiles for the account: exit 0" 0 "$(run --check)"
has "two profiles: the signed-in one wins" "$S/out" "export AWS_PROFILE=playground-admin"

scenario no-crabbox-check
rm "$S/bin/crabbox"
check "crabbox missing, --check: exit 1" 1 "$(run --check)"
has "crabbox missing, --check: says what it would install" "$S/out" "install openclaw/tap/crabbox (not done: --check changes nothing)"
check "crabbox missing, --check: changes nothing" "" "$(changes)"
lacks "crabbox missing: stops before the network step" "$S/out" "[2/5]"

scenario no-crabbox-fix
login_stub
rm "$S/bin/crabbox"
echo 2.6.9 >"$S/rsync_version"
check "crabbox and rsync 3 missing, fix: exit 0" 0 "$(run)"
has "fix: installs both with brew" "$S/calls" "brew install openclaw/tap/crabbox rsync"
has "fix: checks Homebrew is reachable first" "$S/calls" "curl -sS -o /dev/null --max-time 10 https://formulae.brew.sh"

scenario brew-unreachable
rm "$S/bin/crabbox"
echo https://formulae.brew.sh >"$S/unreachable"
check "Homebrew unreachable: exit 1" 1 "$(run)"
has "Homebrew unreachable: says so" "$S/out" "cannot reach Homebrew at https://formulae.brew.sh"
check "Homebrew unreachable: installs nothing" "" "$(changes)"

scenario linux
rm "$S/bin/crabbox"
echo Linux >"$S/os"
check "Linux, crabbox missing: exit 1" 1 "$(run)"
has "Linux: points to the release page" "$S/out" "https://github.com/openclaw/crabbox/releases"
check "Linux: never runs brew" "" "$(grep '^brew' "$S/calls" || true)"

scenario old-crabbox
login_stub
echo 0.84.0 >"$S/crabbox_version"
check "crabbox older than the pin: fixed, exit 0" 0 "$(run)"
has "old crabbox: upgraded" "$S/calls" "brew upgrade openclaw/tap/crabbox"

scenario control-unreachable
echo https://headscale.ops.oxy.tech >"$S/unreachable"
printf '{"BackendState":"NeedsLogin","Self":{}}' >"$S/ts_status"
check "control server unreachable: exit 1" 1 "$(INTERACTIVE=1 run)"
has "control server unreachable: names it" "$S/out" "cannot reach the private network's control server"
lacks "control server unreachable: no login attempted" "$S/calls" "tailscale login"

scenario ts-signed-out
login_stub
printf '{"BackendState":"NeedsLogin","Self":{}}' >"$S/ts_status"
check "tailscale signed out, no terminal: exit 1" 1 "$(run)"
has "tailscale signed out, no terminal: names the command" "$S/out" "tailscale login --login-server https://headscale.ops.oxy.tech"
check "tailscale signed out, terminal: exit 0" 0 "$(INTERACTIVE=1 run)"
has "tailscale signed out, terminal: signs in" "$S/calls" "tailscale login --login-server https://headscale.ops.oxy.tech"

scenario other-tailnet
login_stub
printf '{"BackendState":"Running","Self":{"DNSName":"laptop.example.ts.net."}}' >"$S/ts_status"
check "another tailnet, terminal, no --yes: exit 1" 1 "$(INTERACTIVE=1 run)"
has "another tailnet: leaves it" "$S/out" "left Tailscale on laptop.example.ts.net."
lacks "another tailnet: does not switch unasked" "$S/calls" "tailscale login"
check "another tailnet, --yes: exit 0" 0 "$(INTERACTIVE=1 run --yes)"

scenario ts-cli-off-path
login_stub
rm "$S/bin/tailscale"
printf '#!/bin/bash\nexec %s "$@"\n' "$stubs/tailscale" >"$S/tailscale_app"
chmod +x "$S/tailscale_app"
check "Tailscale app without its CLI on PATH: fixed, exit 0" 0 "$(run)"
has "app CLI: writes a wrapper into Homebrew's bin" "$S/out" "fixed  tailscale -> $S/tailscale_app ($S/brew/bin/tailscale)"
has "app CLI: the wrapper runs the app's binary" "$S/brew/bin/tailscale" "exec \"$S/tailscale_app\" \"\$@\""

scenario ts-cli-no-homebrew # review F1: no brew to write the wrapper into stops with a message, not a silent set -e exit
rm "$S/bin/tailscale" "$S/bin/brew"
printf '#!/bin/bash\nexec %s "$@"\n' "$stubs/tailscale" >"$S/tailscale_app"
chmod +x "$S/tailscale_app"
check "Tailscale app without its CLI, no Homebrew: exit 1" 1 "$(run)"
has "no Homebrew: says how to get the CLI" "$S/out" "Install CLI"
has "no Homebrew: says where it stopped" "$S/out" "Stopped at step 2"

scenario sign-in-under-check # review F2: --check says a sign-in needs a person, the text the skill sorts by
rm "$S/aws/playground-admin.signed_in"
check "expired session, --check: exit 1" 1 "$(run --check)"
has "--check, sign-in: says it needs your browser" "$S/out" "needs your browser"
has "--check, sign-in: says to run it in a terminal" "$S/out" "Run it yourself in a terminal"
scenario ts-signed-out-under-check
printf '{"BackendState":"NeedsLogin","Self":{}}' >"$S/ts_status"
check "tailscale signed out, --check: exit 1" 1 "$(run --check)"
has "--check, tailscale: says it needs your browser" "$S/out" "needs your browser"
scenario ts-missing-under-check
rm "$S/bin/tailscale"
check "Tailscale app missing, --check: exit 1" 1 "$(run --check)"
has "--check, Tailscale app: says it needs your password" "$S/out" "needs your password"
scenario no-terminal-tool-fix # a fix with no browser in it still says "without --check", not "needs your browser"
rm "$S/bin/crabbox"
run --check >/dev/null
lacks "--check, missing tool: no browser claimed" "$S/out" "needs your"

scenario profile-flag # review F3
login_stub
check "--profile names the playground profile: exit 0" 0 "$(run --check --profile playground-admin)"
has "--profile: the source reads as a flag, apart from the name" "$S/out" "profile playground-admin (from --profile)"
check "--profile names no profile: exit 1" 1 "$(run --check --profile nope)"
has "--profile, unknown: the source reads as a flag" "$S/out" "no AWS profile named nope (from --profile)"

scenario help-relative # review F4: --help from scripts/crabbox, by a relative path
rc=0
(cd "$repo/scripts/crabbox" && PATH="$S/bin:/bin" /usr/bin/env bash ./setup.sh --help >"$S/out" 2>&1) || rc=$?
check "./setup.sh --help from scripts/crabbox: exit 0" 0 "$rc"
has "--help: prints the usage" "$S/out" "--check"

scenario no-profile
rm "$S/aws/playground-admin.sso_account_id" "$S/aws/playground-admin.signed_in"
printf 'prod\n' >"$S/aws/profiles"
login_stub
check "no profile for the account, no terminal: exit 1" 1 "$(run)"
has "no profile: writes oxy-playground for the account" "$S/calls" "aws configure set sso_account_id 618867225814 --profile oxy-playground"
has "no profile: then needs the person's browser" "$S/out" "aws sso login --profile oxy-playground"
lacks "no profile, no terminal: no sign-in attempted" "$S/calls" "aws sso login"
check "no profile, terminal: exit 0" 0 "$(INTERACTIVE=1 run)"
has "no profile, terminal: exports the new one" "$S/out" "export AWS_PROFILE=oxy-playground"

scenario name-taken
rm "$S/aws/playground-admin.sso_account_id"
printf 'oxy-playground\n' >"$S/aws/profiles"
echo 111111111111 >"$S/aws/oxy-playground.sso_account_id"
check "oxy-playground exists for another account: exit 1" 1 "$(run)"
has "name taken: never overwrites it" "$S/out" "a profile named oxy-playground exists but is for account 111111111111"
lacks "name taken: writes nothing" "$S/calls" "aws configure set"

scenario expired
login_stub
rm "$S/aws/playground-admin.signed_in"
check "expired session, --check: exit 1" 1 "$(run --check)"
has "expired, --check: quotes AWS's error" "$S/out" "Token has expired"
check "expired session, terminal: exit 0" 0 "$(INTERACTIVE=1 run)"
has "expired, terminal: signs in" "$S/calls" "aws sso login --profile playground-admin"

scenario denied
touch "$S/aws/deny_ec2"
check "no ec2 permission: exit 1" 1 "$(run --check)"
has "denied: says what it may not do" "$S/out" "profile playground-admin may not list boxes in ap-southeast-1"

scenario config-mode
login_stub
chmod 644 "$S/crabbox.yaml"
check "config mode 644, --check: exit 1" 1 "$(run --check)"
check "config mode 644, fix: exit 0" 0 "$(run)"
check "config mode: now 600" 600 "$(python3 -c 'import os,sys; print(oct(os.stat(sys.argv[1]).st_mode & 0o777)[2:])' "$S/crabbox.yaml")"

scenario coordinator
login_stub
rm "$S/coordinator" "$S/registered"
check "coordinator signed out, no terminal: exit 1" 1 "$(run)"
has "coordinator, no terminal: stops at step 4" "$S/out" "Stopped at step 4"
check "coordinator signed out, terminal: exit 0" 0 "$(INTERACTIVE=1 run)"
has "coordinator, terminal: runs coordinator-login" "$S/calls" "coordinator-login"

scenario managed-mode
login_stub
rm "$S/registered"
check "signed in but mode managed: fixed, exit 0" 0 "$(run)"
has "managed mode: set back to registered" "$S/calls" "crabbox config set-broker --url https://crabbox.ops.oxy.tech --mode registered"

scenario doctor
login_stub
printf 'ok      config\nfailed  provider aws RequestExpired\n' >"$S/doctor"
check "doctor finds a problem: exit 1" 1 "$(run --check)"
has "doctor: shows the failed line" "$S/out" "failed  provider aws RequestExpired"

scenario cloud
check "in a cloud session: exit 2" 2 "$(EXTRA_ENV=CLAUDE_CODE_REMOTE=true run)"
has "cloud: points to cloud-session.sh" "$S/out" "run scripts/crabbox/cloud-session.sh instead"

scenario bad-args
check "unknown argument: exit 2" 2 "$(run --nope)"

if [ "$fails" = 0 ]; then echo "all passed"; else echo "$fails failed"; exit 1; fi
