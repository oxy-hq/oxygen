# Build and run Oxy on a remote box (Crabbox)

For engineers. [Crabbox](https://github.com/openclaw/crabbox) leases a Linux arm64 box in the
`oxy-playground` AWS account, copies your working tree to it, and builds and runs the app there, so your
laptop stays free while cargo runs.

Use it for a cold `cargo build -p oxy-server`, a full run of the app, or a second build machine. Do not
use it for a quick `cargo check` (the copy to the box costs more than it saves) or for anything that needs
a macOS binary.

Other readers: agents use
[`.claude/skills/crabbox-remote-build/SKILL.md`](../../.claude/skills/crabbox-remote-build/SKILL.md), which
also holds the measurements and the reason behind each script. Whoever looks after the AWS side (limits,
cost, the build cache bucket, the private network router) uses `docs/crabbox.md` in the infrastructure repo.

## Set up once

```bash
brew install openclaw/tap/crabbox
brew install rsync          # macOS's own rsync makes every sync about twice as slow
aws sso login --profile oxy-playground
```

You need a profile named `oxy-playground` (account 618867225814) in `~/.aws/config`. Every SSO user is an
administrator in that account, so there is no access to ask for.

Your laptop must also be on the company's private network, because every box joins it and is reached
there, not at its public address. Install the [Tailscale app](https://tailscale.com/download), version
1.104.4 or newer, and sign in with your `oxy.tech` Google account:

```bash
tailscale login --login-server https://headscale.ops.oxy.tech                   # macOS
tailscale up --login-server https://headscale.ops.oxy.tech                      # Linux
```

`up.sh` checks this first and says so if the laptop is not on it.

Then `crabbox doctor` should print no `failed` line. It wants its own config file at mode 0600:
`chmod 600 "$(crabbox config path)"`.

Use Crabbox through these scripts only. Do not run `crabbox init` or install Crabbox's own published
skill in this repo: both assume a setup we do not have (the skill's "Crabbox's own skill and commands"
section says what fails).

## A session

Pick a slug that is yours alone, for example `<your-name>-<branch>`. One slug is one box.

```bash
export AWS_PROFILE=oxy-playground                     # every command below needs it

scripts/crabbox/up.sh <slug>                          # lease, sync, build, start the app
                                                      # (--no-app before <slug>: lease and sync only)
crabbox tunnel --id <slug> --local-port 3000 3000     # keep it running in a second terminal
```

Open <http://127.0.0.1:3000/dev-login?as=staff>. `?as=` also takes `owner`, `member`, `operator` and
`partner`. `up.sh` takes 3 to 4 minutes when the build cache is recent, 6 to 9 when `main` has moved on
since the cache was built, and about 15 when there is no cache it can use.

After each edit on the laptop:

```bash
crabbox run --id <slug> --no-hydrate --shell 'scripts/crabbox/rebuild-app.sh'
```

That syncs, rebuilds and restarts the server: about 70 s for a one-line edit. Add `--web` after
`rebuild-app.sh` when `web-app/` changed. If the build fails, the app keeps running the previous binary.

Any other cargo command goes through `cargo.sh`, because bare `cargo` on the box rebuilds everything:

```bash
crabbox run --id <slug> --no-hydrate --script scripts/crabbox/cargo.sh -- test -p oxy-auth
```

When you are done:

```bash
scripts/crabbox/down.sh <slug>
```

## Open the app over the private network (no tunnel)

Every box is on the company's private network as `crabbox-<slug>`, so you can skip the tunnel and open
`http://crabbox-<slug>.tailnet.oxy.tech:3000/dev-login?as=staff`, the "Private URL" `up.sh` prints.

Everyone at the company who is on the private network can open that URL and sign in to your box. A box
holds seeded demo data only. Keep it that way: no real customer data on a box.

## One box for all your worktrees (`rjust`)

A pilot: instead of one box per task, lease **one** box, slug `<user>-shared`, and build and test on it
from every worktree at once.

```bash
scripts/crabbox/rjust unit oxy-auth          # any just recipe, from any worktree or subdirectory
scripts/crabbox/rjust status                 # slots held, the queue, worktree directories, disk, memory
scripts/crabbox/rjust down                   # stop the box, from any worktree
```

`rjust` leases the box with `up.sh --no-app` the first time, syncs the worktree into its own directory
on the box (`/work/wt/<worktree>-<hash8>`), seeds that directory from the build cache by hardlink on its
first run, and runs the recipe there under the build lease (2 slots). Output streams back and `rjust`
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

## Limits and cost

A box costs about $0.52 an hour. At most 4 run in the account at once; `up.sh` refuses a fifth, and
`crabbox list --provider aws` shows whose they are. A box nobody uses removes itself after one to two
hours, and every box after 4 hours. Still run `down.sh`, so that the place is free for someone else.

## What is on the box

- Tracked files, and untracked files that git does not ignore. Gitignored files such as `.env` stay on the
  laptop. Check `git status` for an untracked secrets file before the first sync.
- No AWS, GitHub or LLM credentials, so chat runs in the app fail.
- Nothing that lasts. Everything on the box, its Postgres data included, is lost when it stops.

## When something goes wrong

| What you see | What to do |
| ---- | ---- |
| `Crabbox boxes running in this account: 4. The limit is 4.` | The list under it shows the slugs. Stop yours, or ask the owner of an old one |
| `no m9gd.2xlarge capacity there; trying the next place` | Nothing to do: AWS had no free box of that type in that zone, and `up.sh` tries the other zones, then `r9gd.2xlarge` |
| `no capacity for m9gd.2xlarge r9gd.2xlarge in any of ...` | Every zone was full for both types. Try again in a few minutes |
| AWS refuses the launch for a vCPU limit | Seven boxes already run. Stop one |
| `Network is unreachable` in the middle of a command | The laptop slept. Run `down.sh <slug>` and start again |
| `waiting for reusable workspace owner`, for about 3 minutes | An earlier `crabbox` command against this box was killed. Wait; never run two commands against one box at once |
| `up.sh` prints a `NOTE` about the build cache | The cache is older than your tree: slower, not wrong. `scripts/crabbox/refresh-cache.sh` rebuilds it from `main` (about 17 minutes; it needs a clean checkout of `origin/main`) |
| `Run 'cargo fetch' in this repo on the laptop … then retry` | Your `Cargo.lock` names a private dependency revision the laptop's cargo has not fetched. Run `cargo fetch` on the laptop, then `up.sh` again |
| The box seems stale or out of sync | `down.sh <slug>`, then `up.sh` again. Never `crabbox run --full-resync`: it moves the build off the restored cache, and the next build starts from nothing |
| `aws` or `crabbox` reports an expired token | `aws sso login --profile oxy-playground` |
| The app does not answer on port 3000 | The tunnel is not running, or the app is down: `crabbox run --id <slug> --no-hydrate --no-sync --script scripts/crabbox/run-app.sh` |
| `This laptop is not on the company's private network` | Join it once (*Set up once*), or reconnect the Tailscale app, then run `up.sh` again |
| `The box for <slug> is running but does not answer on the private network` | `up.sh` found your box in AWS and will not lease a second one. Check `tailscale status` on the laptop. A box leased before 2026-12-02 is not on the network: `CRABBOX_NETWORK=public` for it, or `down.sh <slug>` and start over |
| The private URL does not load | Tailscale is disconnected on the laptop (`tailscale status`), or the box is from before 2026-12-02 and has none. Use the tunnel meanwhile |
