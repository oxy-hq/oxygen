# Build and run Oxy on a remote box (Crabbox)

For developers. [Crabbox](https://github.com/openclaw/crabbox) leases an EC2 Linux arm64 box in the
`oxy-playground` AWS account, copies your working tree to it, builds and runs the app there, and shows it
on your laptop through an SSH tunnel, or at a private URL when your laptop is on the company's private
network. Your laptop stays free while cargo runs.

Agents use the same scripts through the skill in
[`.claude/skills/crabbox-remote-build/SKILL.md`](../../.claude/skills/crabbox-remote-build/SKILL.md), which
also holds the measurements and the reasons behind each script. This file is the short version.

Use it for a cold `cargo build -p oxy-server`, a full run of the app, or a second build machine. Do not
use it for a quick `cargo check` (the copy to the box costs more than it saves) or for anything that needs
a macOS binary.

## Set up once

```bash
brew install openclaw/tap/crabbox
brew install rsync          # macOS's own rsync makes every sync about twice as slow
aws sso login --profile oxy-playground
```

`oxy-playground` is the sandbox AWS account (618867225814). Every SSO user is an administrator in it, so
no extra access is needed; you only need a profile of that name in `~/.aws/config`.

## A session

Pick a slug that is yours alone, for example `<your-name>-<branch>`. One slug is one box.

```bash
export AWS_PROFILE=oxy-playground          # every command below needs it

scripts/crabbox/up.sh <slug>               # lease, restore the build cache, sync, build, start the app
crabbox tunnel --id <slug> --local-port 3000 3000    # keep it running in a second terminal
```

Open <http://127.0.0.1:3000/dev-login?as=staff>. `up.sh` takes 3 to 4 minutes when the build cache is
recent, 6 to 9 when `main` has moved on since the cache was built, and about 15 when there is no cache
it can use.

To open the app without the tunnel, see
[Open the app over the private network](#open-the-app-over-the-private-network-no-tunnel).

After each edit on the laptop:

```bash
crabbox run --id <slug> --no-hydrate --shell 'scripts/crabbox/rebuild-app.sh'
```

That syncs the tree, rebuilds the server and restarts it: about 70 s for a one-line edit. If the build
fails, the app keeps running the previous binary and the command exits with cargo's exit code. Add
`--web` after `rebuild-app.sh` when `web-app/` changed.

Any other cargo command goes through `cargo.sh` (bare `cargo` on the box rebuilds everything):

```bash
crabbox run --id <slug> --no-hydrate --script scripts/crabbox/cargo.sh -- test -p oxy-auth
```

When you are done:

```bash
scripts/crabbox/down.sh <slug>
```

## Open the app over the private network (no tunnel)

The company runs a private WireGuard network with Headscale, the open-source Tailscale control server.
A laptop on it reaches the box's private address directly, so there is no second terminal to keep open,
and the URL also works from your phone or for a teammate.

**It needs the subnet router in `oxy-playground`**, which is in the infrastructure repo
(`oxy-playground/tailscale-subnet-router.tf`) and has to be applied by an admin. To see whether it is
there: `tailscale status` lists a device named `oxy-playground-router`. If it does not, use the tunnel.
The tunnel always works and needs none of this.

### Join the network, once per device

Install the [Tailscale app](https://tailscale.com/download), version 1.104.4 or newer, and point it at
our server instead of Tailscale's:

```bash
tailscale login --login-server https://headscale.ops.oxy.tech                   # macOS
tailscale up --login-server https://headscale.ops.oxy.tech --accept-routes      # Linux
```

A browser opens for Google sign-in; use your `oxy.tech` account. On Linux `--accept-routes` is required,
or the box's address is never routed. On macOS the app accepts routes without a setting, and the same
login server can be set from the menu bar icon (hold Option, Debug, Custom Login Server). Phones and
Windows: `docs/private-access.md` in the infrastructure repo. The sign-in lasts 30 days.

### In a session

When the app has started, `up.sh` prints two ways to open it. The second is the private URL:

```
2. Private URL: http://10.20.48.213:3000/dev-login?as=staff
```

Open it. The address belongs to that one box: a new box has a new address, so take it from the output
each time (`crabbox run --id <slug> --no-hydrate --no-sync --script scripts/crabbox/run-app.sh` prints
it again).

`?as=` takes `staff`, `owner`, `member`, `operator` or `partner`.

### What it changes, and what it does not

- **Only the app's port (3000) is reachable this way.** `crabbox` itself (SSH, the sync, `crabbox run`)
  still uses the box's public address, which admits your own address only. Do not pass `--tailscale` to
  `crabbox` or set `CRABBOX_TAILSCALE`: its own way of joining a box is refused by our Headscale version
  (0.29 refuses a pre-auth key together with `--advertise-tags`, which Crabbox always passes).
- **Everyone on the private network can open your box's app and sign in to it.** A request through the
  router does not come from the box itself, so `run-app.sh` allows dev sign-in from any address that can
  reach port 3000. That is every signed-in `oxy.tech` person, and nobody on the internet: the box's
  security group admits port 3000 from the router only. What they get is the seeded demo data. Do not
  put real customer data on a box.
- **The connection is plain HTTP.** It is encrypted between your laptop and the router (WireGuard) and
  not between the router and the box, inside the playground network.
- **A coding agent on your laptop** can use the private URL in its browser tool when the laptop is on
  the network. An agent that runs in the cloud is not on the network and cannot.

## What is running, and what it costs

```bash
crabbox list --provider aws                # every box in the account, with its slug
```

A box is an `m8gd.2xlarge` (8 vCPU, 32 GB) at $0.46 an hour on demand, about $0.48 with its 200 GB root
volume. That is about $1.90 for the longest a box can live (4 hours) and about $3.90 for an 8-hour day.

What keeps the number of boxes and the cost down:

| Limit | Value | Enforced by |
| ---- | ---- | ---- |
| Boxes running in the account | 4 | `up.sh` refuses to lease another one. Change it with `CRABBOX_MAX_BOXES`. A bare `crabbox warmup` is not checked |
| vCPUs running in the account | 64, room for seven boxes | AWS (the account's on-demand quota). This is the only limit nobody can step over |
| A box nobody uses | 60 minutes after the last `crabbox` command against it ended | The box itself: a timer on it reads its expiry and powers it off, and AWS then terminates it. Checked on 2026-12-01: an idle box was gone 2.5 minutes after its expiry |
| A box whose command or tunnel was cut off (the laptop slept, the terminal was closed) | 2 hours after that command started | The same timer, which gives such a box one more hour |
| A box's whole life | 4 hours, 5 at the most | The same timer |
| Size of one box | 8 vCPU | `.crabbox.yaml` in this repo |
| The account's monthly spend | $350, of which other things use about $290 | A budget that emails the AWS alert mailbox. It warns; it stops nothing |

So a forgotten box removes itself, after it has cost between $0.50 and $2.40. Still run `down.sh`: until
the box is gone it takes one of the four places, and the $60 a month the budget leaves is about 120
box-hours for everyone together.

## What is on the box

- Tracked files and untracked files that git does not ignore. Gitignored files such as `.env` stay on the
  laptop. Check `git status` for an untracked secrets file before the first sync.
- No AWS credential, no GitHub credential, no LLM keys. Chat runs in the app fail for that reason.
- Nothing you need to keep. Everything on the box is lost when it stops, including its Postgres data.

## When something goes wrong

| What you see | Cause and what to do |
| ---- | ---- |
| `Crabbox boxes running in this account: 4. The limit is 4.` | The list under it shows the slugs. Ask the owner of an old one, or stop yours |
| AWS refuses the launch for a vCPU limit | Seven boxes already run. Stop one |
| `Network is unreachable` in the middle of a command | The laptop slept. `up.sh` holds it awake; the edit-loop commands do not. Run `down.sh <slug>` and start again |
| `waiting for reusable workspace owner`, for about 3 minutes | An earlier `crabbox` command against this box was killed. Wait; then never run two commands against one box at once |
| `up.sh` prints a `NOTE` about the build cache | The cache is older than your tree, so more compiles on the box. It is slower, not wrong. `scripts/crabbox/refresh-cache.sh` rebuilds the cache from `main` (about 17 minutes; it needs a clean checkout of `origin/main` and a `cargo fetch`) |
| `aws` or `crabbox` reports an expired token | `aws sso login --profile oxy-playground` |
| The app does not answer on port 3000 | The tunnel is not running, or the app is down: `crabbox run --id <slug> --no-hydrate --no-sync --script scripts/crabbox/run-app.sh` |
| The private URL does not load | In order: Tailscale is disconnected (`tailscale status`); the list has no `oxy-playground-router` (the router is down or not applied: use the tunnel); on Linux, routes are not accepted (`tailscale set --accept-routes`); the address is from an earlier box; the app was started before this change and listens on loopback only (`run-app.sh` says so when it ends: run `stop-app.sh`, then `run-app.sh`, both through `crabbox run`) |

## The scripts

On the laptop: `up.sh`, `down.sh`, `refresh-cache.sh`, `seed-cargo-git.sh`, `presign.py`, `lib.sh`.
On the box: `rebuild-app.sh`, `build-app.sh`, `run-app.sh`, `stop-app.sh`, `cargo.sh`, `setup-box.sh`,
`prepare-workdir.sh`, `wait-restore.sh`, `pack-cache.sh`, `install-cargo-git.sh`, `source-mtimes.py`.
Each one says what it does in its first lines.
