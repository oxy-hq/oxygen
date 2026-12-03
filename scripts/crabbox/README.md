# Getting started: build and run Oxy on a remote box (Crabbox)

For engineers. [Crabbox](https://crabbox.sh) leases a Linux arm64 box in the `oxy-playground` AWS account,
copies your working tree to it, uncommitted changes included, and builds and runs the app there. You keep
editing on your laptop, and its CPU stays free while cargo runs.

Use it for a cold `cargo build -p oxy-server`, a full run of the app, or a second build machine. Do not
use it for a quick `cargo check` (the copy to the box costs more than it saves) or for anything that needs
a macOS binary.

This walkthrough goes from installation to the app open in your browser, an edit rebuilt on the box, and
the box stopped. It takes 10 to 15 minutes the first time.

Use Crabbox through these scripts only. Do not run `crabbox init` or install Crabbox's own published
skill in this repo: both assume a setup we do not have (the agent skill's "Crabbox's own skill and
commands" section says what fails).

## Step 1. Install

```bash
brew install openclaw/tap/crabbox
brew install rsync awscli      # macOS's own rsync makes every sync about twice as slow
```

Check it:

```bash
crabbox --version
```

```
0.84.0
```

The scripts in this folder were tested with 0.84.0.

## Step 2. Log in

There is no `crabbox login` here. We use Crabbox in direct-provider mode: it calls AWS with your own SSO
session, and no coordinator sits in between. So logging in means an AWS profile named `oxy-playground`
in `~/.aws/config`:

```ini
[profile oxy-playground]
sso_start_url  = https://oxy-tech.awsapps.com/start
sso_region     = us-west-2
sso_account_id = 618867225814
sso_role_name  = AdministratorAccess
region         = us-west-2
```

Every SSO user is an administrator in that account, so there is no access to ask for. Then:

```bash
aws sso login --profile oxy-playground
export AWS_PROFILE=oxy-playground          # every command below needs it
```

Your laptop must also be on the company's private network, because every box joins it and is reached
there, not at its public address. Install the [Tailscale app](https://tailscale.com/download), version
1.104.4 or newer, and sign in with your `oxy.tech` Google account, once per device:

```bash
tailscale login --login-server https://headscale.ops.oxy.tech                   # macOS
tailscale up --login-server https://headscale.ops.oxy.tech                      # Linux
```

`up.sh` checks this first and says so if the laptop is not on it.

Check it all from the repo root:

```bash
crabbox doctor
```

```
ok      provider-selection provider=aws source=repo_config selected=true
ok      rsync    /opt/homebrew/bin/rsync
ok      provider provider=aws timeout=10s auth=ready control_plane=ready ... region=us-west-2 default_type=m9gd.2xlarge
```

No line should say `failed`. `auth=ready` means the SSO session works. `doctor` wants its own config file
at mode 0600: `chmod 600 "$(crabbox config path)"`. When a command later reports an expired token, run
`aws sso login` again.

## Step 3. Start a box

Pick a slug that is yours alone, for example `<your-name>-<branch>`. One slug is one box.

```bash
scripts/crabbox/up.sh alice-fix-login
```

`up.sh` leases the box, restores the build cache, syncs your tree, builds the web app and the server,
starts Postgres and the backend, and seeds demo data. (`--no-app` before the slug stops after the lease
and the sync.) It prints each step with its time:

```
build cache: oxygen-internal/20261201T031721Z-99b43e42d (commit 99b43e42d)
==> warmup
leased cbx_abcdef123456 slug=alice-fix-login provider=aws server=i-... type=m9gd.2xlarge ... tailscale=crabbox-alice-fix-login idle_timeout=1h0m0s expires=...
ready ssh=crabbox@crabbox-alice-fix-login:2222 network=tailscale workroot=/work/crabbox
<== warmup took 100s
...
Two ways to open the app:
1. Tunnel (always works). On the laptop run: crabbox tunnel --id <slug> --local-port 3000 3000
   then open: http://127.0.0.1:3000/dev-login?as=staff
2. Private URL: http://crabbox-alice-fix-login.tailnet.oxy.tech:3000/dev-login?as=staff
...
Total 200s.
```

It takes 3 to 4 minutes when the build cache is recent, 6 to 9 when `main` has moved on since the cache
was built, and about 15 when there is no cache it can use.

What goes to the box: tracked files, and untracked files that git does not ignore. Gitignored files such
as `.env` stay on the laptop. Check `git status` for an untracked secrets file before the first sync. The
box holds no AWS, GitHub or LLM credentials, so chat runs in the app fail.

## Step 4. Open the app

In a second terminal, and keep it running:

```bash
crabbox tunnel --id alice-fix-login --local-port 3000 3000
```

Open <http://127.0.0.1:3000/dev-login?as=staff>. You are signed in as a staff user on seeded demo data.
`?as=` also takes `owner`, `member`, `operator` and `partner`.

Or skip the tunnel and open the "Private URL" from Step 3's output (see *Open the app over the private
network* below).

## Step 5. Edit, then rebuild

Edit on the laptop as usual. Then:

```bash
crabbox run --id alice-fix-login --no-hydrate --record-local --shell 'scripts/crabbox/rebuild-app.sh'
```

That syncs what changed, rebuilds the server and restarts it: about 70 s for a one-line edit. It ends with:

```
rebuild-app: build <n>s, restart <n>s
```

If the build fails, the command exits with cargo's exit code and the app keeps running the previous binary.

## Step 6. Run any other command

Cargo commands go through `cargo.sh`, because bare `cargo` on the box rebuilds everything:

```bash
crabbox run --id alice-fix-login --no-hydrate --record-local --script scripts/crabbox/cargo.sh -- test -p oxy-auth
```

Output streams to your terminal and the command returns the remote exit code.

## Step 7. Stop the box

```bash
scripts/crabbox/down.sh alice-fix-login
```

Everything on the box is lost, its Postgres data included. A box costs about $0.52 an hour, and at most 4
run in the account at once (`up.sh` refuses a fifth), so stop yours when you are done. A forgotten box
removes itself after one to two hours without use, and every box after 4 hours.

## Common variations

Rebuild after every save, without running a command each time:

```bash
crabbox watch --id alice-fix-login --no-hydrate --idle-exit 30m --shell -- scripts/crabbox/rebuild-app.sh
```

Rebuild the web app too, when `web-app/` changed:

```bash
crabbox run --id alice-fix-login --no-hydrate --record-local --shell 'scripts/crabbox/rebuild-app.sh --web'
```

Restart the app. The database keeps its data, because Postgres stores it in a Docker volume that outlives
the container:

```bash
crabbox run --id alice-fix-login --no-hydrate --no-sync --script scripts/crabbox/stop-app.sh
crabbox run --id alice-fix-login --no-hydrate --no-sync --script scripts/crabbox/run-app.sh
```

For an empty database, remove that volume between the two commands. `run-app.sh` then creates it again and
seeds the demo data:

```bash
crabbox run --id alice-fix-login --no-hydrate --no-sync --shell 'sudo docker volume rm oxy-postgres-data'
```

See every box in the account and whose it is:

```bash
crabbox list --provider aws
```

### Read back what an earlier run printed

The commands in this guide pass `--record-local`. It keeps each run's output on your laptop, and nowhere
else: the last 100 runs, for 30 days. List them, newest first:

```bash
crabbox history --source local --limit 5
```

Each line is one run: its id (`run_…`), `status=succeeded` or `status=failed`, the exit code, how long it
took and the command. A run also prints its id at its end, in the `run details` line. Then read one back:

```bash
crabbox logs run_<id> --source local --tail 100
```

Two things to know:

- Keep `--source local`. Once you have signed in to the coordinator ([`coordinator.md`](coordinator.md)),
  these commands ask it by default, and it keeps no output.
- A run started without `--record-local` is not recorded, and neither is anything run through `rjust`,
  which does not go through `crabbox run`. To record every `crabbox run` without the flag, add this to the
  file that `crabbox config path` prints:

  ```yaml
  history:
    local:
      enabled: true
  ```

  With that setting a run stays unrecorded only if it says so, with `--record-local=false`. The record
  keeps the command line as typed, so the scripts here pass that flag on the three runs whose command
  line carries a presigned URL (in `up.sh`, `refresh-cache.sh` and `verify-ci-cache.sh`). Do the same for
  any command of your own that has a secret among its arguments.

### Open the app over the private network (no tunnel)

Every box is on the company's private network as `crabbox-<slug>`, so you can skip the tunnel and open
`http://crabbox-<slug>.tailnet.oxy.tech:3000/dev-login?as=staff`, the "Private URL" `up.sh` prints.

Everyone at the company who is on the private network can open that URL and sign in to your box. A box
holds seeded demo data only. Keep it that way: no real customer data on a box.

## Bring a failed CI run to a box

When CI fails on your pull request, see what failed without opening the run in a browser:

```bash
scripts/crabbox/ci-replay.sh https://github.com/oxy-hq/oxygen-internal/actions/runs/<id>
```

It reads the run with your `gh` login and prints each failed job and step, the commands CI ran in the
step that failed, and the error lines:

```
run 47014425810 on refactor/domain-s2d-platform-handles: failure
  failed job: Build oxy   step: Build

== Build oxy
   CI ran:
     cargo build
   errors:
     error[E0433]: cannot find module or crate `oxy_platform` in this scope
     error: could not compile `oxy-api-observability` (lib) due to 4 previous errors; 1 warning emitted
```

Then run the failing command on a box. Check out the commit that failed and lease the box from it (the box
gets your working tree, not the run's), and give the cargo command through `cargo.sh`:

```bash
scripts/crabbox/ci-replay.sh <id> alice-fix-login -- scripts/crabbox/cargo.sh check -p oxy-api-observability
```

It ends with one of two lines:

- `REPRODUCED on alice-fix-login`, exit 0: the command failed on the box as it did in CI. You have the
  failure in front of you; fix it and use the edit loop above.
- `NOT REPRODUCED`, exit 1: the command passed on the box, or failed in some other way. That is also how a
  replay ends once your fix is in.

The script is a thin layer over Crabbox's `capsule` commands. It keeps what it captured, your command
and each replay's outcome under `.crabbox/`, which git ignores. Not every CI step can run on a box: the
box has cargo and node, and no GitHub or AWS credentials.

## One box for all your worktrees (`rjust`)

A pilot: instead of one box per task, lease **one** box, slug `<user>-shared`, and build and test on it
from every worktree at once.

```bash
scripts/crabbox/rjust unit oxy-auth          # any just recipe, from any worktree or subdirectory
scripts/crabbox/rjust status                 # slots held, the queue, worktree directories, disk, memory
scripts/crabbox/rjust down                   # stop the box, from any worktree
```

`rjust` leases the box with `up.sh --no-app` the first time, syncs the worktree into its own directory
on the box (`/work/wt/<worktree>-<hash8>`), seeds that directory on its first run with a copy-on-write
clone of the box's build cache (incremental caches included), and runs the recipe there under the build
lease (2 slots), at the cache's own path so the clone's incremental caches apply. `just wt-release`
removes the slot's directory from the box, and idle directories are removed when the disk is over budget. Output streams back and `rjust`
exits with the recipe's exit code. It does not run the app, and it never uses `crabbox run`, so do not
point `crabbox run` or `rebuild-app.sh` at the shared box. The worktree directories go with the box;
the next `rjust` leases a new one and seeds again. How it works, what it measured and what it does not
do yet: "One box for all your worktrees" in the skill.

A new worktree directory is seeded from `/work/oxygen-internal`, which holds the build cache as
restored, often a day older than `main`. To seed from `main` instead, warm the seed (a proposal under
review):

```bash
scripts/crabbox/rjust warm-seed              # send origin/main's tree to the box and build its test targets there
export RJUST_WARM_SEED=1                     # or: after each recipe, warm it in the background when main has moved
```

The box cannot pull from GitHub, so the laptop sends the tree. A warm build waits for a free moment (it
never starts while a build slot is held) and a new directory waits for a warm build in progress before
it is seeded. Directories that already exist are not re-seeded. `export RJUST_WARM_SWEEP=1` also deletes
the units each warm build did not read, which keeps the seed from growing by about 24 GiB per 20 merges.

## When a step fails

| What you see | What to do |
| ---- | ---- |
| `aws` or `crabbox` reports an expired token | `aws sso login --profile oxy-playground` |
| `AWS_PROFILE is not set` | `export AWS_PROFILE=oxy-playground` |
| `This laptop is not on the company's private network` | Join it once (Step 2), or reconnect the Tailscale app, then run `up.sh` again |
| `Crabbox boxes running in this account: 4. The limit is 4.` | The list under it shows the slugs. Stop yours, or ask the owner of an old one |
| `no m9gd.2xlarge capacity there; trying the next place` | Nothing to do: AWS had no free box of that type in that zone, and `up.sh` tries the other zones, then `r9gd.2xlarge` |
| `no capacity for m9gd.2xlarge r9gd.2xlarge in any of ...` | Every zone was full for both types. Try again in a few minutes |
| AWS refuses the launch for a vCPU limit | Seven boxes already run. Stop one |
| `Network is unreachable` in the middle of a command | The laptop slept. Run `down.sh <slug>` and start again |
| `waiting for reusable workspace owner`, for about 3 minutes | An earlier `crabbox` command against this box was killed. Wait; never run two commands against one box at once |
| `up.sh` prints a `NOTE` about the build cache | The cache is older than your tree: slower, not wrong. `scripts/crabbox/refresh-cache.sh` rebuilds it from `main` (about 17 minutes; it needs a clean checkout of `origin/main`) |
| `Run 'cargo fetch' in this repo on the laptop … then retry` | Your `Cargo.lock` names a private dependency revision the laptop's cargo has not fetched. Run `cargo fetch` on the laptop, then `up.sh` again |
| The box seems stale or out of sync | `down.sh <slug>`, then `up.sh` again. Never `crabbox run --full-resync`: it moves the build off the restored cache, and the next build starts from nothing |
| The app does not answer on port 3000 | The tunnel is not running, or the app is down: run `run-app.sh` as under *Common variations* |
| `The box for <slug> is running but does not answer on the private network` | `up.sh` found your box in AWS and will not lease a second one. Check `tailscale status` on the laptop. A box leased before 2026-12-02 is not on the network: `CRABBOX_NETWORK=public` for it, or `down.sh <slug>` and start over |
| The private URL does not load | Tailscale is disconnected on the laptop (`tailscale status`), or the box is from before 2026-12-02 and has none. Use the tunnel meanwhile |

## Where to go next

- [`.claude/skills/crabbox-remote-build/SKILL.md`](../../.claude/skills/crabbox-remote-build/SKILL.md): what
  agents follow. It also holds the measurements and the reason behind each script.
- [`coordinator.md`](coordinator.md): optional. Sign in to the team's Crabbox coordinator and see your boxes,
  with their load, memory and disk, in a portal.
- `docs/crabbox.md` in the infrastructure repo: limits, cost, the build cache bucket and the private network
  router, for whoever maintains the AWS side.
- [Crabbox's own documentation](https://crabbox.sh/getting-started.html), for commands this guide does not
  use. Here the laptop creates each box itself, so its pages about `crabbox login` and about a coordinator
  that creates boxes do not apply; our coordinator only records them.
