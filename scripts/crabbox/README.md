# Crabbox: build and run Oxy on a remote box

[Crabbox](https://crabbox.sh) leases a Linux arm64 box in the `oxy-playground` AWS account (Singapore), copies your
working tree to it (uncommitted changes included) and builds and runs the app there. Use it for a cold
build, a full run of the app, or a failed CI run. Not for a quick `cargo check`.

## Set up once

```bash
brew install openclaw/tap/crabbox rsync awscli
aws sso login --profile oxy-playground && export AWS_PROFILE=oxy-playground
tailscale login --login-server https://headscale.ops.oxy.tech     # Linux: tailscale up --login-server ...
scripts/crabbox/coordinator-login.sh                              # GitHub sign-in; up.sh refuses without it
```

- **AWS.** The profile is account `618867225814`, role `AdministratorAccess`, region `us-west-2`, start URL
  `https://oxy-tech.awsapps.com/start`. Every command needs `AWS_PROFILE=oxy-playground`.
- **Private network (Tailscale).** Boxes are reached only there. Install the
  [Tailscale app](https://tailscale.com/download), 1.104.4 or newer, and sign in with your `oxy.tech`
  Google account.
- **Coordinator.** Sign in with GitHub (an `oxy-hq` member). It records each box you lease under that
  account, which is how `up.sh` holds everyone to four boxes each, and shows your boxes at
  <https://crabbox.ops.oxy.tech> with their load, memory and disk. It only records: the laptop still
  creates and deletes each box. `coordinator-login.sh --undo` signs out. Never run `crabbox login` or
  `crabbox init` here.

## With Claude (recommended)

Open Claude Code in this repo and ask. Claude follows the `crabbox-remote-build` skill, which has every
detail this page leaves out.

- "Build and run this branch on a Crabbox box and give me the URL."
- "Run `cargo test -p oxy-authn` on a box."
- "Bring this failed CI run to a box and reproduce it: `<run url>`."
- "Stop my box."

Claude cannot do the setup above for you: the logins need your browser.

## By hand

Pick a slug that is yours alone, for example `<name>-<branch>`. One slug is one box.

```bash
scripts/crabbox/up.sh <slug>                  # lease, build, start the app; 3 to 9 minutes; prints the URL
scripts/crabbox/up.sh --size large <slug>     # a bigger box (see "Box sizes"); up.sh --sizes lists them
crabbox run --id <slug> --no-hydrate --shell 'scripts/crabbox/rebuild-app.sh'            # after an edit
crabbox run --id <slug> --no-hydrate --script scripts/crabbox/cargo.sh -- test -p <crate>
scripts/crabbox/ci-replay.sh <run url>        # what failed in a CI run, and how to replay it on the box
scripts/crabbox/demo.sh --video <slug> /admin  # screenshots and a recording of the app, into .crabbox/demo/<slug>/
scripts/crabbox/down.sh <slug>                # stop it; everything on the box is lost
```

Every box has headless Chromium (`$BROWSER`, about 15 to 17 s more per lease). For screenshots of the app use `demo.sh` above; the skill's "Browser on the box" covers other uses.

Open the app at `http://crabbox-<slug>.tailnet.oxy.tech:3000/dev-login?as=staff`. Run cargo on the box
only through `cargo.sh`; bare `cargo` rebuilds everything.

For a shell on the box, `crabbox ssh --id <slug>` prints the `ssh` command to run. An open ssh session
does not count as use, so the box can still remove itself while you are in it.

## Box sizes

Use the default (`standard`) unless you need something else. One build alone is no faster on 16 vCPUs than on
8; extra vCPUs only help when several builds run at once.

| Size | For | Type | vCPU | GiB | $/hour |
| ---- | ---- | ---- | ---- | ---- | ---- |
| `small` | Web changes and light Rust work, one build at a time; about 1.4x slower per edit than `standard`; not for several builds at once or release builds | m9gd.xlarge | 4 | 16 | 0.31 |
| `standard` (default) | One person, one build at a time, the app running | m9gd.2xlarge | 8 | 32 | 0.63 |
| `large` | Several builds at once (the box `rjust` shares between worktrees) | c9gd.4xlarge | 16 | 32 | 1.00 |

Pick one with `up.sh --size <name>` or `CRABBOX_SIZE=<name>`; `up.sh --sizes` prints this table with when to use
each. `CRABBOX_SERVER_TYPES="<type> ..."` names exact instance types and wins over both. Each size lists
one or two more types that `up.sh` falls back to when AWS has no capacity. Prices are Singapore on-demand
per hour, plus about $0.03 for the root volume. At most 4 boxes per person (the box `rjust`
shares counts) and 16 in the account. A box removes itself 60 minutes after the last `crabbox` command
against it, and after 24 hours whatever happens.

The box holds no AWS, GitHub or LLM credentials, so chat runs in the app fail. Gitignored files such as
`.env` stay on the laptop.

## Who used how much

```bash
just crabbox-usage                        # box-hours and estimated cost per person, today
just crabbox-usage --since month --boxes  # this month, and every box with its slug, start and end
```

Read-only, from the laptop (`scripts/crabbox/usage.sh` has the details). `up.sh` tags each box it leases
with `crabbox:owner`, your AWS identity, and `crabbox:slug`; the script reads the owner from each box's
`RunInstances` event in CloudTrail, which also covers boxes from before the tag. A box that removed itself
leaves no end time in AWS, so its end is the last expiry Crabbox set (`est` hours); `low` counts each such
box only to its last recorded event. Cost is the on-demand instance price only.

## Live process agent

Every box runs `crabbox-box-agent.service` (`box-agent.py`, installed by `setup-box.sh`; a box leased before it
existed does not have it). It answers `GET /v1/snapshot` on port 9910 with a JSON snapshot of the box: CPU, load,
memory, swap, disks and every user process (pid, parent, user, state, CPU %, memory, start time, command and
command line). Kernel threads are left out. `GET /healthz` answers `ok`. The Crabbox page in ferret reads it to
show what is running on each box right now.

- **Who can reach it.** The tailnet policy lets only ferret (`tag:ferret`) and admins connect to port 9910. The unit
  also sets `IPAddressDeny=any` with `IPAddressAllow=100.64.0.0/10 127.0.0.0/8`, and the script answers 403 to any
  other peer.
- **Nothing is stored.** It reads `/proc` only when a request arrives, twice 1 s apart, to compute CPU rates. Requests
  that arrive together share one sample, and a snapshot is reused for 1 s. Environment variables are never read.
- **Command lines can contain secrets.** The agent replaces values after `token`, `password`, `passwd`, `secret`,
  `api-key`, `authorization`, any `Bearer` value and the password in `scheme://user:password@host` with `***`. This is
  best effort: a secret passed in an unusual form is not caught. Do not put secrets on command lines.
- **Check it on a box:** `curl -s localhost:9910/v1/snapshot | jq .host` (and `systemctl status crabbox-box-agent`).
- **Test (laptop, no box):** `bash scripts/crabbox/box-agent.test.sh` runs it against a fake `/proc` tree. CI runs it.

## When something fails

| What you see | What to do |
| ---- | ---- |
| An expired token | `aws sso login --profile oxy-playground` |
| `This laptop is not on the company's private network` | Reconnect the Tailscale app, or join as above |
| `The limit is 16` | The account is full. Stop a box of your own, or ask the owner of an old one (`crabbox list --provider aws`) |
| `AWS refused the box: the account's on-demand vCPU quota` | Fewer boxes fit than the scripts allow until AWS grants the larger quota. Stop one of yours, or wait |
| `The limit is 4 per person` | You already run four boxes; the message lists them. Use one, or `down.sh <slug>` first |
| `not signed in to the Crabbox coordinator` | `scripts/crabbox/coordinator-login.sh` |
| `Network is unreachable` mid-command | The laptop slept. `down.sh <slug>`, then `up.sh` again |
| `ERROR: Node step: ...` in the setup output | Node or pnpm did not install, usually an apt mirror outage. Run `up.sh <slug>` again; it reruns the setup on the same box |
| The box seems stale | `down.sh <slug>`, then `up.sh` again. Never `crabbox run --full-resync` |
| `NOTE: this laptop reaches crabbox-<slug> through a Tailscale relay` | Syncs will be slow (about 1 MiB/s). Try another network, or turn on UPnP or NAT-PMP on your router |
| `waiting for the stopped box crabbox-<slug> to leave the private network` | Headscale keeps a stopped box's name for about 6 minutes. Wait, or use another slug (`CRABBOX_STALE_NAME_WAIT=<seconds>` sets the limit) |
| A warning or a `NOTE` about the coordinator | Not a failure. The command carries on |
