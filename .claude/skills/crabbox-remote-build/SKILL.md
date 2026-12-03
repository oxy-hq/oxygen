---
name: crabbox-remote-build
description: Use when a heavy Rust build or a full run of the Oxy app would tie up the laptop, or several agents each need their own build machine. Leases an EC2 Linux arm64 box with Crabbox (oxy-playground account), restores a build cache from S3, syncs the working tree, builds and runs the app there, and shows it on the laptop through an SSH tunnel. Also says which of Crabbox's own commands and flags work here (timings, proof for a PR) and replaces Crabbox's generic published skill, which must not be installed in this repo. Triggers on "build on a remote box", "crabbox", "crabbox init", "crabbox skill", "offload the build", "run the app remotely", "I need a second build machine", "cargo build is hogging my laptop", "time the run on the box". Not for a quick `cargo check`, and not for anything that needs a macOS binary.
---

# Build and run Oxy on a Crabbox box

Crabbox leases an EC2 box, joins it to the company's private network (Headscale) as `crabbox-<slug>`, rsyncs the local working tree to it, and runs commands there over SSH on the private network. The app listens on port 3000 on the box and is reached through `crabbox tunnel`, or at `http://crabbox-<slug>.tailnet.oxy.tech:3000` (see "View and verify"). The box holds one credential: the Headscale pre-auth key it joined with (`tag:crabbox`, reusable, ephemeral, 90 days), which any code on the box can read from the instance's user data. A device joined with it gets only `tag:crabbox`, which the Headscale policy lets open no connection and lets members reach on 22, 2222 and 3000; that exposure was accepted on 2026-12-02, the same way the subnet routers' keys are kept in SSM. No AWS, GitHub or LLM credential is on the box.

A new box restores a build cache from S3: a `target/` built from `main` and the cargo registry and git databases. Only what differs on your tree is compiled, so a fresh box reaches a running app in about 3.5 minutes instead of 15 when the cache is recent, and in 6 to 9 minutes when `main` has moved on since it was built (see "Timings").

`scripts/crabbox/README.md` is the short version of this file for people: setup, one session, cost, and what to do when something fails.

## When to use it

- A cold `cargo build -p oxy-server` or a full run of the app would tie up the laptop.
- Several agents work in parallel and each needs its own build machine.
- Several worktrees of one developer build and test at once: `scripts/crabbox/rjust` shares one box between them ("One box for all your worktrees" below).

This is the remote exception to `oxy-run-and-verify`'s "`just up`, not hand-started servers" rule. `just up` needs the local machine, so on the box the app is started by `run-app.sh`. On the laptop, `oxy-run-and-verify` still applies. Its local-only parts (`.oxy-dev/state.json`, slot ports, `just up --llm-keys`) do not hold on the box; the `/dev-login?as=<persona>` sign-in is the same.

## When not to use it

- A quick `cargo check` or a small test run: sync and lease overhead is larger than the saving.
- Anything that needs a macOS binary. The box is Linux arm64.

## Prerequisites

1. `brew install openclaw/tap/crabbox`
2. `brew install rsync`. With macOS's built-in rsync a sync with nothing changed took 35-58 s; with rsync 3 it takes 20-27 s.
3. `aws sso login --profile oxy-playground`, then `export AWS_PROFILE=oxy-playground`. Every crabbox command needs it (direct mode uses your AWS SSO login), and `up.sh` uses it to read the cache bucket.
4. `crabbox doctor` reports no `failed` line. It fails when the user config (`crabbox config path`) is not mode 0600: `chmod 600` it.
5. The laptop is on the company's private network: `tailscale status` runs and this device's name ends in `.tailnet.oxy.tech`. `up.sh` checks it and exits with the join command if not. Do not join on the user's behalf: it needs their Google sign-in (`scripts/crabbox/README.md`, "Set up once"; the `oxy-private-network` skill covers the network itself).
6. Only when your `Cargo.lock` names a different revision of a private git dependency (oxy-hq/airform, airlayer, airway-internal, snowflake-rs) than the cache, or there is no cache: `cargo fetch` has been run on the laptop, so they are in `~/.cargo/git/db`. The box cannot fetch them, so `seed-cargo-git.sh` copies them from there.

Settings live in `.crabbox.yaml` (m9gd.2xlarge, Graviton5 as in CI; on-demand, us-west-2; `tailscale:` with `network: tailscale`; `crates/server/dist` re-included in the sync). Read its comments before changing it.

## One-command path

```bash
export AWS_PROFILE=oxy-playground
scripts/crabbox/up.sh <slug>
```

`up.sh --no-app <slug>` does the same up to the sync and builds and starts nothing: a box for builds and tests only. `setup-box.sh` installs CI's nextest (`NEXTEST_VERSION`) and times `apt-get` out, retrying once against `ports.ubuntu.com`.

It runs warmup, then `prepare-workdir.sh` (pins the build path and starts the cache restore and the toolchain install in the background), then one run that syncs the tree and runs `setup-box.sh`, `build-app.sh` and `run-app.sh`. It prints the seconds each step took, then the tunnel and stop commands. If the lease already exists it skips warmup. On a failure it prints the stop command.

It prints a NOTE when the cache does not match your tree: another Rust version (the cache is not restored), another `Cargo.lock`, or a private git dependency the cache lacks (it then runs `seed-cargo-git.sh`). A NOTE means the box is slower, never wrong: see "The build cache".

`CRABBOX_CACHE=none scripts/crabbox/up.sh <slug>` builds everything on the box (about 15 minutes).

For a slug that has no box yet, `up.sh` first counts the Crabbox boxes running in the account and exits 1 without leasing when there are already `CRABBOX_MAX_BOXES` (4). It prints their slugs. Do not raise the limit to get past it: stop a box of your own that you no longer need, or tell the user. See "Limits on boxes and cost".

## Edit loop

Edit locally, then:

```bash
crabbox run --id <slug> --no-hydrate --record-local --shell 'scripts/crabbox/rebuild-app.sh'
```

That one run syncs the tree, rebuilds `oxy-server` through `cargo.sh` and restarts the backend. It is one run because every `crabbox run` costs about 20 s on top of its command; as three runs (build, stop, start) the same edit took 119 s, as one it takes 70 s. `rebuild-app.sh`:

- builds while the backend keeps serving the old binary. If the build fails, the run exits with cargo's exit code and the old backend is still up.
- restarts the backend only when the build produced a new binary. Postgres and its data are kept.
- ends with the line `rebuild-app: build <n>s, restart <n>s`.

If the web app changed, pass `--web` (`--shell 'scripts/crabbox/rebuild-app.sh --web'`). It then runs `build-app.sh`, which rebuilds the web bundle before the binary.

Measured 2026-12-01 on one m8gd.2xlarge box, on the laptop's clock:

| Case | One run | Of which |
| ---- | ---- | ---- |
| One-line edit in `crates/server` | 70 s and 71 s | sync 27 s, cargo 9 s, restart 9 s |
| Nothing changed | 55 s | sync 25 s, cargo 1 s, no restart |
| One-line edit in `crates/core` | 80 s | sync 23 s, cargo 20 s, restart 9 s |
| A build that fails | 60 s, exit 101 | the old backend still answered `/api/version` |
| `--web`, edits in `web-app` and `crates/server` | 95 s | sync 32 s, web build and cargo 30 s, restart 9 s |

The rest of each run, about 20 s, is what Crabbox spends before and after the command: a run of `true` with `--no-sync` took 20 s, and with a sync 47 s. The 9 s restart is 5 s for the backend to exit, 2 s until `/api/ready` answers and 2 s of seeding.

Run every other cargo command on the box through `cargo.sh`, never as bare `cargo`:

```bash
crabbox run --id <slug> --no-hydrate --record-local --script scripts/crabbox/cargo.sh -- test -p oxy-auth
```

Bare cargo is correct but slow: it misses `CARGO_PROFILE_DEV_DEBUG=0`, so it shares nothing with the artifacts on the box and compiles all 1,100 crates, and it skips the mtime step below, so after any sync it rebuilds every workspace crate (311 s measured).

Every command that syncs costs 20-27 s even when nothing changed. Pass `--no-sync` whenever no local file changed since the last sync.

To stop the app, run `stop-app.sh`; to start it again, `run-app.sh`; each with `crabbox run --id <slug> --no-hydrate --no-sync --script scripts/crabbox/<name>`. `stop-app.sh` removes the Postgres container but not its data: `run-app.sh` mounts the named Docker volume `oxy-postgres-data`, which outlives the container, so the restarted app has the same database. For an empty database, remove the volume between the two: `crabbox run --id <slug> --no-hydrate --no-sync --shell 'sudo docker volume rm oxy-postgres-data'` (read from the scripts on 2026-12-02; this command has not been run on a box).

`crabbox watch` runs the same script once and then again after every local save:

```bash
crabbox watch --id <slug> --no-hydrate --idle-exit 30m --shell -- scripts/crabbox/rebuild-app.sh
```

Measured the same day: 63 s from a save to the restarted app (63, 63 and 66 s), so 7 s less than a separate run. A failed build was reported 52 s after the save and the next save ran again. It exits by itself once `--idle-exit` has passed without a local change; the period also runs while a build is going, and the default is the lease's idle timeout (60 m). Its docs say it rejects `--script` and `--no-sync`. Stopping it with Ctrl-C was not tested. An agent is better served by one run per edit, which returns the exit code.

How long the rebuild takes depends on which crate the edit is in. Measured 2026-11-30 on an 8 vCPU m8g.2xlarge box that had built everything itself, so no cache was restored on it, with `main` merged in (74 crates). Each edit appended one public function that nothing calls, then ran `cargo build -p oxy-server`; three runs per crate:

| Edited crate | Rebuild | Crates compiled |
| ---- | ---- | ---- |
| `oxy-server` (the binary's own crate) | 7 s | 1 |
| `oxy-api-experiment` | 9 s | 3 |
| `oxy-api-custom-apps` (the largest crate) | 32 s | 3 |
| `oxy` (`crates/core`) | 23 s | 31 |
| `oxy-shared` | 25-38 s | 69 |

Stopping and starting the app again with `stop-app.sh` and `run-app.sh`, Postgres and seed included, took 35 s. An edit that changes a type many crates use was not measured and will take longer than these.

These are separate from the numbers under "Timings", which come from boxes restored from the cache (m8gd.2xlarge, the tree before that merge): there a one-line edit in `crates/core` rebuilt in 21-22 s as part of `up.sh`, together with the freshly built web bundle (42 crates), and one in `crates/server` in 2.7 s. The table above was not repeated on a restored box.

### Read an earlier run back instead of running it again

Pass `--record-local` on every `crabbox run` you start, as the commands above do and as `up.sh` does for
its own. Crabbox then keeps that run's output on the laptop (the last 100 runs, 30 days), and a build or
test whose output you no longer have can be read again without spending another run on the box:

```bash
crabbox history --source local --limit 5                 # id, status, exit code, duration, command
crabbox logs run_<id> --source local --tail 100          # that run's stdout and stderr
crabbox history --source local --state failed --limit 5  # only the runs that failed
```

- Always pass `--source local`. With the coordinator configured these commands ask it by default, and it
  holds no runs.
- The run id is also in the `run details` line each run ends with.
- The record keeps the command line as typed, so never pass a secret or a presigned URL as an argument to a
  recorded run. Such a run gets `--record-local=false`, which also holds on a laptop whose user config
  records every run: `up.sh`, `refresh-cache.sh` and `verify-ci-cache.sh` pass it on the runs that carry
  presigned URLs. Leaving the flag off is not enough there.
- `rjust` commands are not recorded: they go over ssh, not through `crabbox run`.

## View and verify

1. Run `crabbox tunnel --id <slug> --local-port 3000 3000` in the background (it stays in the foreground). Wait for the line `http://127.0.0.1:3000`.
2. Open `http://127.0.0.1:3000/dev-login?as=staff` in a browser tool. The tunnel makes requests arrive from 127.0.0.1, so dev sign-in works.
3. Check `http://127.0.0.1:3000/api/ready` returns success.

Second way, without the tunnel: `run-app.sh` prints a private URL, `http://crabbox-<slug>.tailnet.oxy.tech:3000/dev-login?as=staff`, the box's own name on the private network (it also prints the 100.x address). The Headscale policy lets every signed-in person reach a `tag:crabbox` device on 22, 2222 and 3000, so no subnet router is involved.

`run-app.sh` sets `OXY_DEV_LOGIN_EMAILS` to the global admins plus the persona emails, unless the caller set it (set-but-empty is treated as unset). The server serves the list it infers from `OXY_GLOBAL_ADMINS` to loopback requests only, and the private URL's requests come from the caller's own tailnet (100.x) address, so the list has to be typed. Consequence: anyone on the private network who can reach port 3000 can sign in without a password and sees the box's demo data. No LLM keys are on the box, so chat runs fail.

## A failed CI run

Do not guess at a CI failure from the pull request page. Read it, then reproduce it on a box:

```bash
scripts/crabbox/ci-replay.sh <run url or id>     # failed jobs and steps, the commands CI ran, the error lines
scripts/crabbox/ci-replay.sh <run> <slug> -- scripts/crabbox/cargo.sh <the cargo arguments CI used>
```

- The first form needs no box. It saves the whole failed-step log to `.crabbox/ci/run-<id>/failed.log`;
  read that file when the dozen error lines it prints are not enough.
- The second form runs the command on the box and ends with `REPRODUCED` (exit 0) or `NOT REPRODUCED`
  (exit 1). Exit 0 means the failure is there, exit 1 that it is not: the reverse of an ordinary command.
  Once it has reproduced, fix it and go back to the edit loop; replay again at the end to see
  `NOT REPRODUCED`.
- The box gets the working tree of the checkout you run it from. Be on the commit that failed (the first
  form prints a NOTE when you are not), and lease the box with `up.sh` from that checkout.
- Use the narrowest command that shows the failure, for example `check -p <crate>` for a compile error and
  `nextest run -p <crate> <test>` for a test, not the whole-workspace command CI ran.
- Measured 2026-12-03 on a real run: a compile error reproduced in 2 min 31 s with the same four
  `error[E0433]` lines CI printed; a command that passes ended `NOT REPRODUCED` in 74 s.

## Why the scripts do what they do

Three things decide whether cargo reuses the restored artifacts and how fast they arrive. All were measured on 2026-11-29 and 2026-11-30; do not remove one without measuring again.

- **The build path is fixed.** Crabbox puts the tree at `/work/crabbox/<lease>/oxygen-internal`, which differs on every box, and rustc's incremental caches are tied to the absolute path. A one-line edit in `crates/core` rebuilt its 35 dependent crates in 21 s at the path the artifacts were built at and in 202 s at another path. `prepare-workdir.sh` makes the lease directory a symlink to `/work/oxygen-internal` before the first sync; cargo sees the real path.
- **Source mtimes follow content.** Cargo compares source mtimes with artifact mtimes, and every sync stamps the files with the laptop's mtimes. Left alone, cargo either rebuilds every workspace crate (files newer than the cache) or skips a crate that changed (a file edited before the cache was built). `cargo.sh` runs `source-mtimes.py apply` first: a file whose content matches what was last built gets that mtime back, a file that differs gets the current time. It takes 1 s.
- **The build path is on local NVMe.** The root volume is gp3 at 125 MB/s, so restoring 16 GB onto it takes over two minutes. `prepare-workdir.sh` formats the instance's local disk and mounts it at `/work`, so the build path and the `rjust` worktree directories beside it (`/work/wt`) share one filesystem. On an instance type without one it uses the root volume and the restore is slower.

## The build cache

The cache is three zstd tarballs in `s3://oxy-playground-crabbox-cache/oxygen-internal/<id>/` (the bucket is terraform-managed in the infrastructure repo): `target/` in two parts and the cargo registry and git databases, 4.0 GiB together. `oxygen-internal/latest.json` names the newest and records the Rust version, `Cargo.lock` and private git revisions it was built from.

The box reads and writes the bucket without a credential. `up.sh` and `refresh-cache.sh` sign one URL per object on the laptop (`presign.py`, valid 15 to 30 minutes) and pass them to the box. Do not give the box an instance profile.

`scripts/crabbox/refresh-cache.sh` builds the cache: it leases a box, builds everything at a clean `origin/main` without the cache, packs and uploads the three tarballs, replaces `latest.json`, stops the box and deletes all but the two newest caches. It takes 15 to 17 minutes and needs `AWS_PROFILE=oxy-playground` and a `cargo fetch` on the laptop. It leases its box through `up.sh`, so it is refused too when the account is at its box limit.

The cache is a starting point; cargo rebuilds whatever differs. Rebuild it when `up.sh` prints a NOTE, or when the first build on a fresh box gets slow:

| What changed since the cache was built | Cost on a fresh box |
| ---- | ---- |
| Workspace code only | the changed crates and their dependents: 3 s for `oxy-server`, 21 s for `crates/core` |
| A dependency in `Cargo.lock` | that crate and everything that depends on it; a widely used one (arrow, datafusion, tokio) approaches the full 11 minutes |
| A private oxy-hq git dependency | the above, plus `seed-cargo-git.sh` (about 1 minute) |
| `rust-toolchain.toml` | the cache is not restored and every crate compiles: about 11 minutes |

Whoever sees the NOTE runs `refresh-cache.sh`; an agent may. Nothing runs it on a schedule yet.

## Rules

- One slug per agent or worktree. Never share a slug between agents.
- Always run `scripts/crabbox/down.sh <slug>` when done. A forgotten box costs about $0.52 an hour until it removes itself, which is 1 to 2 hours after the last command and 5 hours after its launch at the latest ("Limits on boxes and cost"), and until then it takes one of the account's four places.
- Never copy credentials, `~/.config/gh`, or `.env` files with real keys to the box. The sync sends tracked files and untracked files that git does not ignore; gitignored files such as `.env` stay on the laptop (checked 2026-11-30 with `crabbox sync-plan`). An untracked secrets file that is not gitignored would be sent, so check `git status` before the first sync.
- `down.sh` also runs `crabbox cleanup`, which covers the whole account but skips running boxes (checked 2026-11-30 with `--dry-run` while another agent's box was up), so it does not stop another agent's live box.
- The laptop has to stay awake while a command runs on the box. `up.sh` and `refresh-cache.sh` hold it awake themselves on macOS (`caffeinate`); the edit-loop commands do not. If it sleeps mid-command, the command fails with "Network is unreachable" and the box keeps running: stop it with `down.sh` and start again.
- The box is disposable. Everything on it is lost on stop.
- Every box is on the private network, and every command after the lease reaches it there (`network: tailscale` in `.crabbox.yaml`). The public SSH rule in the shared security group is used only while a new box boots: Crabbox rewrites it to the leasing laptop's address on every lease, which on 2026-12-02 cut off other people's boxes four times in 70 minutes while they were reached at public addresses. `up.sh` reads the box's key from SSM `/oxy-playground/tailscale/crabbox-authkey` and passes it to `crabbox warmup` with `TS_CONTROL_URL`; a bare `crabbox warmup` has neither and fails. Rotate the key (`docs/crabbox.md` in the infrastructure repo) if a box may have run something hostile.
- A new box launches like CI's arm64 fleet: `up.sh` tries `m9gd.2xlarge` in us-west-2a, 2b and 2c, then `r9gd.2xlarge` in the same three (`CRABBOX_SERVER_TYPES`, `CRABBOX_SUBNETS` in `lib.sh`), moving on only when AWS answers with a capacity error. `m9gd` was short in 2a once on 2026-12-02. `.crabbox.yaml`'s `serverType` and `subnetId` are only the first choice, for a bare `crabbox warmup`. A box leased before 2026-12-02 has no tailnet address: `CRABBOX_NETWORK=public` for it.
- `up.sh` decides whether the slug already has a box from AWS (the `slug` tag, matched exactly), not from whether SSH answers. If the box exists and does not answer, it exits 1 with "does not answer on the private network" and leases nothing: before this, a failed SSH probe made it lease a second box under a suffixed slug (`<slug>-6c5b`) that nothing used. Never pass a new slug to get around it.
- Never pass `--full-resync` (or its alias `--fresh-sync`). It "resets the remote workdir": on 2026-12-02 it replaced the lease directory's symlink to `/work/oxygen-internal` with a plain directory and synced the whole tree into it (90 s). The restored 14 GB `target/` stayed behind at the pinned path, out of the build's reach, so the next build compiles everything at a new path. A box that looks stale gets `down.sh` and a new `up.sh`.
- Do not run `crabbox init` here, and do not install Crabbox's own published skill (`crabbox init --skill`, `gh skill install openclaw/crabbox …`, `npx skills add … --skill crabbox`). See "Crabbox's own skill and commands".
- Let each `crabbox run` finish, and never run two against one lease at the same time. If the local crabbox process is killed mid-command, the next command on that lease waits about 3 minutes ("waiting for reusable workspace owner") before it runs.

## Limits on boxes and cost

A box is an m9gd.2xlarge at $0.503 an hour on demand in us-west-2 (AWS price list, 2026-12-02; it was an m8gd.2xlarge at $0.461 until then; the r9gd.2xlarge `up.sh` falls back to when no zone has an m9gd is $0.641), about $0.52 with its 200 GB gp3 root volume. Checked on real boxes on 2026-12-01 unless a row says otherwise:

| What is limited | Limit | What enforces it |
| ---- | ---- | ---- |
| Boxes running in the account | 4 (`CRABBOX_MAX_BOXES` in `lib.sh`) | `up.sh`, on the laptop, before it leases a box for a new slug. With one box running and the limit at 1 it exited 1 and leased nothing; for a slug that already had a box it went on. With AWS credentials that do not work it exits with the `aws` error and leases nothing |
| vCPUs running in the account | 64 on-demand (quota L-1216C47A). Two other instances use 6, which leaves room for seven boxes | AWS. Nobody in the account can exceed it |
| Size of one box | 8 vCPU | `serverType` in `.crabbox.yaml`. Nothing stops a local edit of that file |
| A box no command is using | 60 minutes after the last `crabbox` command against it ended (`idleTimeout`) | A systemd timer on the box that Crabbox installs. Every two minutes it reads the box's `expires_at` tag and powers the box off once it has passed; the instance's shutdown behaviour is `terminate`. A box leased with a 3-minute idle timeout and then left alone was terminated 2.5 minutes after its expiry, with the laptop doing nothing |
| A box whose command or tunnel was cut off (the laptop slept, the terminal was closed) | 2 hours after the last command started | The same timer. The box's `state` tag then stays `running`, and per Crabbox's docs a `running` box is removed one hour after its expiry. The tag was seen staying `running` after a tunnel was killed; the extra hour was not watched |
| A box's whole life | 4 hours (`ttl`), 5 when its `state` is `running` at the end | The same timer, per Crabbox's docs. Not watched |
| The account's monthly spend | $350 gross; September to November 2026 were $285 to $294 before any regular Crabbox use, which leaves about 120 box-hours a month | An AWS budget in the management account (`monthly-gross-playground`, infrastructure repo) that emails the AWS alert mailbox on forecast and on actual spend. It stops nothing |
| The build cache in S3 | the two newest caches, 4 GiB each | `refresh-cache.sh` deletes the older ones |

What this adds up to:

- The box count is a check in `up.sh`, not an AWS rule. A bare `crabbox warmup` is not counted against it, and two `up.sh` started in the same second can both pass. The quota of 64 vCPUs is what AWS itself enforces. An IAM policy cannot limit how many instances run, and every SSO user is an administrator in this account.
- A command or an open tunnel moves the expiry only when it starts and when it ends (seen over a 100 s command and a 90 s tunnel). A command longer than the idle timeout still finishes, because a `running` box gets the extra hour.
- An instance carries the tags `crabbox=true`, `slug`, `lease`, `state` and `expires_at`. It carries nothing that names the person who leased it. To find out who started a box, look up its `RunInstances` event in CloudTrail.
- A box that removed itself leaves its EC2 key pair behind. The next `down.sh` anyone runs deletes it (`crabbox cleanup`). No volume or address is left: the root volume is deleted with the instance. The one security group Crabbox created, `crabbox-runners`, stays.
- `crabbox list --provider aws` shows every box in the account with its slug.
- Crabbox has limits on active leases and on monthly spend, per person and for everyone, only when its coordinator creates the boxes. Ours does not (see "The coordinator"): the laptop creates each box, and in that mode Crabbox has none.

## Timings

Measured 2026-11-30 with the committed config. "With the cache" is two full `up.sh` runs on fresh m8gd.2xlarge boxes, from a tree that differed from the cache by a one-line edit in `crates/core`; in the second run every source file also carried a new mtime, as in a fresh worktree. "Without" is `refresh-cache.sh` on an m8g.2xlarge.

| Step | With the cache | Without |
| ---- | ---- | ---- |
| Warmup (lease) | 30 s | 32 s |
| `prepare-workdir.sh` run (waits for Crabbox's bootstrap to finish) | 28-30 s | 45 s |
| Cache restore, in the background (4.0 GiB down, 16 GB written) | 26 s | none |
| Toolchain install (`setup-box.sh`), in the background | done before the sync ended | 61 s |
| First sync (11,200 files, 276 MiB) | 55-63 s | 62 s |
| Copy private git dependencies (`seed-cargo-git.sh`) | skipped | 74 s |
| `pnpm install` and web build | 5 s + 20 s | 6 s + 19 s |
| `cargo build -p oxy-server` | 21-22 s (42 crates) | 691 s (1,124 crates) |
| App start and seed | 5 s | 22 s |
| Whole `up.sh` | 195 s and 200 s | 1,057 s |
| Pack and upload the cache (`pack-cache.sh`) | | 48 s |

| Rebuild after a one-line edit, on a box that built everything itself | | 7-38 s by crate (table under "Edit loop") + 20-27 s sync |

Both columns were measured on the tree before `main`'s crate refactors were merged into this branch (82 workspace crates then, 74 now). The table under "Edit loop" was measured after that merge.

After that merge, on m8gd.2xlarge and against the real bucket: `up.sh` with the cache took 192 s (sync 51 s, cargo 16 s for the same one-line `crates/core` edit, 38 crates), and `refresh-cache.sh` took 858 s to build everything without it (cargo 575 s) plus 47 s to pack and upload.

Edit loop on a box restored from the cache: a one-line edit in `crates/server`, synced and rebuilt through `cargo.sh`, took 43 s on the laptop's clock (sync 16 s, compile 2.7 s, the rest is Crabbox's per-run overhead).

A whole session from `main` (ec3a7a729), 2026-11-30, on a fresh box right after `refresh-cache.sh`, with nothing changed on the tree: `up.sh` 183 s (warmup 33 s, `prepare-workdir.sh` 26 s, sync, setup, build and start 120 s, of which cargo 6 s). Then a one-line edit in `crates/server`: sync and rebuild 48 s on the laptop's clock, `stop-app.sh` and `run-app.sh` 26 s each, and `/api/version` returned the edited text through the tunnel that was already open. `down.sh` took 10 s. `refresh-cache.sh` itself took 15 minutes (cargo 592 s).

The edit loop as one run, 2026-12-01 (`main` at ecc6b4d9a, cache from ec3a7a729, nine commits behind): 70 s for a one-line edit in `crates/server`, against 119 s on the same box for the three runs it replaced (63 s sync and build, 28 s stop, 28 s start). The table under "Edit loop" has the other cases. `up.sh` took 381 s and 375 s on those two boxes, of which cargo 177 s and 180 s.

The same day as the whole session above, with a cache built six hours earlier and `main` 14 commits further on (21 of the 74 workspace crates touched, no third-party version changed): `up.sh` 511 s, of which cargo 254 s.

Other cargo numbers, m8g.2xlarge: a one-line edit in `crates/core` at another workspace path, 202 s; all 82 workspace crates with every dependency cached, 311 s. On 2026-11-29, before the cache existed, an 8 vCPU box built cold in 10m41s and a 16 vCPU box (m8g.4xlarge) in about 9 minutes.

## One box for all your worktrees (`rjust`)

A pilot that changes how a box is used, not the box. You lease **one** box, slug `<user>-shared`, and
every session in every worktree builds and tests on it through `rjust`: 3 to 5 sessions on one box
instead of one box per task.

```bash
scripts/crabbox/rjust unit oxy-auth                  # any just recipe, from any worktree or subdirectory
scripts/crabbox/rjust test-crate oxy-api-threads
scripts/crabbox/rjust status                         # slots, queue, worktree directories, disk, memory
scripts/crabbox/rjust down                           # stop the box, from any worktree
```

`rjust` takes the same arguments as `just` and exits with the recipe's exit code. Its output streams back
as the recipe runs. Use it where you would run a heavy `just` recipe locally. It does not run the app:
use `up.sh` for that.

### Set up once

As for `up.sh` ("Prerequisites"). `rjust` sets `AWS_PROFILE=oxy-playground` when it is not set. Private `oxy-hq` git dependencies come from
the build cache; when your `Cargo.lock` names another revision, `rjust` copies your laptop's bare clone,
so run `cargo fetch` once on the laptop if it says so.

### What one call does

1. **Find or lease the box.** If `<user>-shared` answers over ssh, use it. If not, and no box with that
   slug runs, lease one with `scripts/crabbox/up.sh --no-app <user>-shared` from the current worktree:
   lease, cache restore, toolchain and sync, no app. A local lock makes five sessions that start
   together lease one box, not five. When the slug is still held by an earlier lease (a box that
   stopped answering), Crabbox leases under a suffixed slug such as `<user>-shared-a804`; `up.sh`
   then uses that slug for its remaining steps and prints `CRABBOX_SLUG <slug>`, and `rjust` keeps it in
   `~/.cache/rjust/<slug>/slug` for ssh, heartbeats, `status` and `down` (`rjust down` clears it).
   **One box per slug.** Before leasing, `rjust` looks in AWS for a running `<user>-shared` or
   `<user>-shared-<4 hex>` and uses it; with two or more running it refuses and names them, and it never
   leases while one runs, even one that does not answer. It records the suffixed slug from up.sh's
   `leased` line even when a later up.sh step fails, so the next call finds that box instead of leasing
   another (2026-12-03: three boxes in nine minutes before this). A box whose cache restore failed is
   refused at its first recipe (`wait-restore.sh`): stop it with `rjust down`. And rjust leases only from
   a worktree whose `scripts/crabbox/`, `.crabbox.yaml` and `scripts/seed-target.py` match `origin/main`
   (uncommitted edits count), since those scripts set up the box everyone shares; otherwise it prints
   the diff and refuses. `RJUST_LEASE_FROM_WORKTREE=1` overrides it, to test changes to those scripts.
2. **Connect with plain ssh.** `crabbox ssh --id <slug>` prints the ssh command for the box; `rjust`
   keeps it in `~/.cache/rjust/<slug>/` with a control master, so the calls of one run share a
   connection. It never uses `crabbox run`: Crabbox allows one `crabbox run` per box at a time, and
   several sessions build at once. Crabbox binds a lease to one checkout and every worktree is a
   checkout of its own, so after the lease `rjust` runs every `crabbox` command from the repository's
   main checkout: the first moves the claim there (`--reclaim`), and no worktree needs one after that.
   So `crabbox run` from a worktree against the shared box would need `--reclaim`; `rjust` never uses
   it.
3. **Sync the worktree into its own directory**, `/work/wt/<worktree>-<hash8>`, beside the build path on
   the box's local disk (`prepare-workdir.sh` mounts it at `/work`), where the hash is of the
   worktree's path on the laptop. One worktree feeds one directory, so its incremental cache stays warm.
   `rsync -a --checksum --delete`, without `target/`, `.git`, `node_modules/`, `web-app/dist/`,
   `.oxy-dev/`, `.worktrees/`, `.env*` and `.DS_Store`, and without anything git ignores. So, as with
   Crabbox, tracked files and untracked files git does not ignore reach the box; a gitignored secrets
   file does not. Check `git status` for an untracked secrets file that is not ignored. Nothing in the
   build reads `.git` (`crates/server/build.rs` takes the commit from `GITHUB_SHA`).
4. **Seed a new directory** from `/work/oxygen-internal`, where Crabbox restored its build cache. On an
   XFS `/work` (a box leased since this change, when the instance has a local disk and `mkfs.xfs`) its whole `target/`, `incremental/` included, is a
   copy-on-write clone (`cp -a --reflink=always`, about 1 s); on an older ext4 box
   `scripts/seed-target.py` hardlinks the artifacts and copies in the mtime manifest. `web-app/dist` is copied (`crates/server` embeds it; after `--no-app` it holds only
   the tracked files, so a recipe that builds `oxy-server` rebuilds that crate once).
5. **Run the recipe** in the matching subdirectory, at the fixed path when the directory was cloned (see
   "What seeding buys" below), with `OXY_BUILD_SLOTS` and
   `CARGO_PROFILE_DEV_DEBUG=0` set. Before it runs, `scripts/crabbox/source-mtimes.py` gives every file
   whose content the manifest knows its recorded mtime back and stamps changed files now, as Crabbox's
   own `cargo.sh` does after its sync. `setup-box.sh` installs CI's nextest. If you interrupt `rjust`
   (Ctrl-C, or a SIGTERM to rjust alone), its ssh session closes and the recipe on the box is killed
   with it and its build slot is freed.

`CARGO_PROFILE_DEV_DEBUG=0` is not optional: the cache was built with it, it is part of cargo's
profile hash, and without it nothing restored would be reused.

### The build lease on the box

The recipes already run under `scripts/build-lease.py`, and every worktree directory on the box is
built by the same Linux user, so the lease is box-wide. `rjust` sets `OXY_BUILD_SLOTS` to
`RJUST_BUILD_SLOTS`, **2 by default**.

The lease's own formula, `min(cores / 6, RAM GiB / 8)`, gives 1 on an 8 vCPU / 32 GiB box. Why 2:

- One slot serializes every session. With 3 to 5 sessions, a 2-minute test run behind two others is a
  6-minute wait, and part of each held slot is not compiling: test binaries run, testcontainers start,
  a link is one long single process.
- Two slots fit in memory. One oxy debug link peaks near 4.6 GB, and one slot was sized at 8 GiB; two
  slots stay well under 32 GiB (no app runs on a box leased with `--no-app`).
- Two do not fit in CPU when both compile at once: each cargo takes all 8 vCPUs, so two compiling
  together each take about twice as long. That is no worse than queueing for the same work, and
  better whenever one of them is linking or running tests.
- More than 2 starts to thrash: 3 compiles at once on 8 vCPUs, and 3 links can pass 14 GB.

Set `RJUST_BUILD_SLOTS=1` to measure the other side. Read the waiting lines and `rjust status` before
changing the default.

### `rjust status`

Prints, from the box:

- each held slot: seconds held, the worktree directory and the command;
- the queue: every `build-lease.py` still waiting, oldest first;
- the worktree directories with the space each takes beyond what it shares with `/work/oxygen-internal`
  (hardlinked artifacts are counted once);
- free disk on the build disk, memory, and load.

It does not lease a box when there is none.

### Lifetime: the box goes, and its directories with it

A Crabbox box removes itself 60 minutes after the last `crabbox` command against it, and lives 4 hours,
5 at the most ("Limits on boxes and cost"). Plain ssh does not move that idle
expiry, so `rjust` runs `crabbox heartbeat` when it starts, every 10 minutes while a recipe runs, and
when it ends. It cannot extend the 4-hour life.

The heartbeat is best effort: one of two heartbeats sent at the same moment from two worktrees failed
in the pilot, and `rjust` only warns.

The worktree directories are on the box's local NVMe disk, so they go when the box goes. The next
`rjust` after that finds no box, leases a new one with `up.sh --no-app` and seeds each worktree's
directory again on its first run there. The cost is the lease (once per box) and a seeded first build per
worktree. Nothing needs cleaning up by hand: the per-lease disk is the garbage collector. A `cargo clean`
in `/work/oxygen-internal` does not touch `/work/wt`. Each run warns
when the build disk has less than `RJUST_MIN_FREE_GB` (default 60) free.

When you are done for the day, stop the box from any worktree (it runs `down.sh` from the main
checkout, where the claim is):

```bash
scripts/crabbox/rjust down
```

Do not run `crabbox run`, `rebuild-app.sh` or `cargo.sh` against the shared box while you use `rjust`:
they sync into `/work/oxygen-internal`, which is the seed every new worktree directory is made from, and
they build outside the lease.

### Measured

One `tay-shared` box (m8gd.2xlarge), two worktrees, 2026-12-02. Times are end to end on the laptop.

| Step | Time |
| ---- | ---- |
| Lease with `up.sh`, before `--no-app` existed (warmup 30 s, prepare 27 s, sync 28 s, app build 307 s, of which cargo 283 s because `Cargo.lock` had moved since the cache) | 29 min. 17 of them were `apt-get` in `setup-box.sh` stalled on one mirror connection, until it was killed; `setup-box.sh` now times apt out and retries another mirror |
| First sync of a worktree (11,500 files, 278 MiB) | 30 to 36 s |
| Seeding a new worktree directory (1,430 units: 2,449 files hardlinked, 13,286 copied) | 1 s |
| First `rjust unit oxy-auth` in a seeded directory: compiles `oxy-auth` only, 444 tests | 43 s, of which sync 5 s and cargo 6 s |
| First `rjust unit oxy-auth` in the second worktree, seeded the same way | cargo 5.8 s |
| A one-line edit in `crates/auth`, then `rjust unit oxy-auth` | 13 s, of which sync 5 s and cargo 1.4 s |
| A sync with nothing changed (`--checksum` reads the whole tree on both sides) | 5 s |
| Disk per worktree directory after its first build, beyond what it shares | 850 to 900 MB |

A second box, leased by `rjust` with `up.sh --no-app` after the Crabbox changes, 2026-12-02:

| Step | Time |
| ---- | ---- |
| Lease (`--no-app`): warmup 30 s, prepare 27 s, setup 924 s, private git dependencies 50 s | 17 min. The mirror was slow again (about 150 KB/s, not silent); this run predates the download time limit in `setup-box.sh` |
| First `rjust unit oxy-auth` in each of two worktrees, seeded | 2 min 14 s and 2 min 11 s of cargo: the cache was a day older than the tree (2,257 files changed, `Cargo.lock` moved), and with `--no-app` nothing on the box had compiled that drift yet, so each new directory compiles it once |
| Disk per worktree directory after that first build | 1.8 GB |
| `rjust down` from the second worktree | stopped the box |

With `RJUST_BUILD_SLOTS=1` and both worktrees running at once, the second printed the lease's
`build-lease: all 1 build slot(s) busy, waiting` and `got a slot after 2s`. These crates are small; the
slot count needs a real day's load to judge, not this one.

A stale cache costs every new worktree directory the drift once. When `up.sh` prints its `NOTE` about
`Cargo.lock`, `scripts/crabbox/refresh-cache.sh` is the fix.

Not exercised in the pilot, so treat as untested: a re-lease and re-seed after the box expired, killing the recipe by interrupting `rjust` while it holds
a slot, copying private git dependencies (`push_git_deps`), `rjust test-crate` with testcontainers, and
two slots under real compile load.

### What seeding buys, and what it does not

Seeding hands over every artifact the cache has, so a new worktree directory does not compile the
dependency graph again. It does not hand over a warm edit loop:

- **Incremental caches are tied to the absolute path, so every directory builds at the same one.**
  rustc rejects an incremental cache made at another working directory (`working_dir` is `[TRACKED]` in
  rustc's `options.rs`; `--remap-path-prefix` is tracked too, and its value would differ per worktree,
  so it cannot help). So on an XFS box `shared-box.sh` runs each recipe in a private mount namespace with
  the worktree directory bind-mounted over `/work/oxygen-internal`: every directory, and the seed, build
  at that one path, and the cloned `incremental/` applies. Only that recipe's processes see the mount, so
  two directories build at the path at once, each in its own namespace, and the seed stays the seed for
  everyone else. Because no path differs, the clone needs none of `seed-target.py`'s path rewriting, and
  copy-on-write makes a write on either side private to it. On an ext4 box (hardlinks) a directory builds
  at its own path, and the first build of each workspace crate there is a full compile of that crate.
- **The cache holds what `cargo build -p oxy-server` builds.** Recipes that resolve another feature set
  can need units the cache does not have, and build them on their first run. In the pilot
  `just unit oxy-auth` and `just unit oxy-shared` needed none: only the crate under test compiled.
  `just check` builds check-mode units, which the cache has none of.
- **The cache is from `main` when it was made.** Crates that differ in your worktree rebuild, with
  everything downstream of them.

### Warming the seed (`rjust warm-seed`)

A proposal under review. New worktree directories are seeded from `/work/oxygen-internal`, which on a
new box holds the build cache as restored: built from `main` up to a day ago, and only with the units
`cargo build -p oxy-server` needs. `rjust warm-seed` keeps it at `main` instead.

```bash
scripts/crabbox/rjust warm-seed              # origin/main; or name a ref: rjust warm-seed <commit>
export RJUST_WARM_SEED=1                     # after each recipe, in the background, when main has moved
```

- **The laptop sends the tree.** The box has no GitHub credential, so it cannot pull. `warm-seed` runs
  `git archive` of the commit on the laptop and rsyncs it to `/work/rjust/seed-src` under a lock
  (`/work/rjust/stage.lock`), copying any private git dependency that tree needs, as a recipe does.
- **The box builds it in the seed.** `shared-box.sh warm` copies the staged tree into
  `/work/oxygen-internal`, restores mtimes by content, runs `just test-build` (`RJUST_WARM_RECIPE`)
  under the build lease at `nice 10`, records the manifest and writes `target/.rjust-warm.json`.
- **One at a time; the tree staged last wins.** A second `warm-seed` while one builds stages its tree
  and returns; the running one builds it next. A failed build leaves the mark where it was.
- **Never while a build slot is held.** `warm` checks the lease slots first and does nothing if one is
  held; the next `warm-seed` tries again. Once started it holds one slot like any recipe.
- **A new directory waits for a warm build in progress** before it is seeded, so it never copies a
  half-built seed, and a warm waits for a directory being seeded. Existing directories are never
  re-seeded; warming helps new ones only.
- **`RJUST_WARM_SEED` tries a commit once.** It compares `main` with the commit a warm last *started*
  at, so a warm in progress, or one that failed on a broken `main`, is not restaged after every recipe.
- **`RJUST_WARM_SWEEP=1` deletes the units the warm build did not read** (off by default). Cargo never
  deletes a superseded unit, so without it the seed grows by about 24 GiB per 20 merges. cargo-sweep
  0.8.0 cleans nothing here: it looks for `target/debug/.fingerprint`, which cargo 1.100's layout
  (`target/debug/build/<pkg>/<hash>/{out,fingerprint}`) does not have. `shared-box.sh` applies its rule
  to that layout instead: a unit whose `fingerprint/` files were not read during the build, by atime,
  is deleted. `/work` is mounted `noatime`, so the sweep remounts it `strictatime,lazytime` and checks
  that a second read moves the atime; if not, it skips. It runs only after a successful build and only
  when no build slot is held. `incremental/` is left alone, and is now what grows.
- `rjust status` shows the commit the seed was built at.

Measured 2026-12-02 on one m8gd.2xlarge box (`tay-cache-bench`), with nothing else running. The tree in
every new directory was `d9ab2c0ca`, the last `main` that compiled that day; first build is
`just test-build` in a fresh `/work/wt` directory, end to end on the box.

| Seed built at | Age | Merges behind | First build | Crates compiled |
| ---- | ---- | ---- | ---- | ---- |
| build cache as restored (99b43e42d, `oxy-server` units only) | 26.8 h | 86 | 379 s | 165 |
| the same commit, test targets built | 26.8 h | 86 | 395 s | 92 |
| a749c803c | 6.5 h | 26 | 313 s | 79 |
| f2e41cdea | 1.5 h | 6 | 269 s | 56 |
| d9ab2c0ca | 0 | 0 | 127 s | 5 |

`just unit oxy-server`: 308 s from the 26.8 h seed, 187 s from the current one. A seed pays off only
at or next to `main`: that day's merges touched low crates (`oxy-config`, `agentic-core`), so even one
merge recompiled about 50 workspace crates, and even at zero drift the first build in a new path
compiles each workspace crate it touches once (incremental caches are path-bound, above) and runs
every test binary to list it.

One warm step in the seed, staging included:

| Step | Time | Crates compiled |
| ---- | ---- | ---- |
| first warm after a lease (build cache to test targets) | 385 s | 160 |
| 1 merge | 210 s | 51 |
| 5 merges | 283 s | 56 |
| 20 merges | 302 s | 79 |
| 60 merges | 429 s | 90 |

Steps coalesce (latest wins), so a busy afternoon costs one build at a time, not one per merge. A seed
with the test targets built is 137 GB (86 GB of units, 51 GB incremental), so it cannot become the S3
cache, which is 4.1 GiB in three archives of at most 5 GB each.

What the seed is made of, and what the sweep removes (same box, 2026-12-02; each inode counted once):

| | after the first warm (d9ab2c0ca) | 19 merges later (7e7519b76) | after the sweep |
| ---- | ---- | ---- | ---- |
| linked test and bin executables | 16.9 GiB | 31.1 GiB | 16.2 GiB |
| incremental/ | 19.0 GiB | 27.7 GiB | 27.9 GiB |
| .rlib + .rmeta | 8.6 GiB | 9.8 GiB | 6.8 GiB |
| build scripts, OUT_DIRs, proc macros, other | 1.1 GiB | 1.2 GiB | 1.0 GiB |
| **total** | **45.6 GiB** | **69.8 GiB** | **51.9 GiB** |

After the sweep, a no-op `test-build` in the seed compiled 0 crates, and a new directory's first
`test-build` compiled 5 in 115 s (127 s without the sweep). A sweep frees less on a busy box: the seed's
files are hardlinked (or, on XFS, reflinked) into every worktree directory seeded from it, which is what
`rjust forget` and the gc (below) reclaim.

### Copy-on-write seeding and worktree cleanup (measured 2026-12-02)

One m9gd.2xlarge box, no other build running. The seed was built at `main` (c2c483832) by
`RJUST_WARM_RECIPE=build-backend rjust warm-seed` (410 s cold: that lease's cache restore had failed),
and every row starts from that same seed. The XFS rows ran on an XFS image loop-mounted on the ext4
disk, so their times are if anything slow. The edit is one line appended to `crates/core` (crate `oxy`;
it and 13 dependents rebuild), then `cargo build -p oxy-server` under the build lease.

| How the directory was seeded | Seed time | Disk added | First build | First edit | Second edit |
| ---- | ---- | ---- | ---- | ---- | ---- |
| hardlinks, own path (`seed-target.py`, ext4: what rjust did) | 1 s | 2.4 GiB after the first build, 4.0 after the edits | 20 s (2 crates) | 25 s | 10 s |
| reflink clone of all of `target/`, fixed path (XFS) | 1.0 s | 0.66 GiB (the tree and metadata), 2.3 after the edits | 2 s (0 crates) | **10 s** | 8 s |
| the same clone without `incremental/`, fixed path | 1.2 s | 0.64 GiB | 1 s (0 crates) | 39 s | 9 s |
| full copy, fixed path (ext4, no reflink) | 17 s | 13.5 GiB | 12 s | 8 s | |

- **The clone carries the edit loop**: 10 s for the first edit where the hardlinked directory took 25 s
  and the clone without `incremental/` 39 s. The fixed path alone does the same, but at a full copy's
  13.5 GiB per directory.
- **A clone is write-safe.** After the seed was rebuilt (the same edit, 14 crates), the stale clone's
  `.rlib`/`.rmeta` checksums were unchanged.
- **A stale directory pins the seed's old data.** Deleting one clone after that one seed rebuild freed
  2.3 GiB. Hardlinks pin the same way: a swept or rebuilt seed unit's inode lives on in every directory
  linked to it, on top of the 2.4 to 4 GiB each hardlinked directory compiled itself. So the disk
  policy is deleting idle directories:
  - `just wt-release` runs `rjust forget` in the background, which removes that worktree's directory
    (never while a recipe runs there). The next claim of the slot re-clones it in about a second.
  - Before seeding a new directory, `shared-box.sh` removes the least recently built directories while
    `/work` uses more than `RJUST_DISK_BUDGET_GB` (120), and any no recipe ran in for `RJUST_IDLE_DAYS`
    (3). A directory whose recipe is running holds a lock that both skip.

### Exit codes

`rjust` exits with the recipe's code. `just check` and `just build-backend` pipe cargo through `grep`
and end in `|| true`, so they always exit 0: read their output, or use `just unit` / `just test-crate`
when the code matters.

### Options

| Variable | Default | What |
| ---- | ---- | ---- |
| `RJUST_SLUG` | `<user>-shared` | which box |
| `RJUST_USER` | `$USER` | the `<user>` in the slug |
| `RJUST_BUILD_SLOTS` | 2 | `OXY_BUILD_SLOTS` on the box |
| `RJUST_MIN_FREE_GB` | 60 | warn below this much free disk |
| `RJUST_DISK_BUDGET_GB` | 120 | before seeding a new directory, remove the least recently built worktree directories while `/work` uses more |
| `RJUST_IDLE_DAYS` | 3 | ... and any directory no recipe ran in for this many days |
| `RJUST_LEASE_FROM_WORKTREE` | unset | `1` leases even when this worktree's crabbox scripts differ from `origin/main`'s |
| `RJUST_DRY_RUN` | unset | `1` prints the sync and run commands and touches nothing |
| `RJUST_WARM_SEED` | 0 | `n` warms the seed in the background after a recipe when `origin/main` is `n` or more merges past it; 0 never |
| `RJUST_WARM_RECIPE` | `test-build` | what `warm-seed` builds in the seed |
| `RJUST_WARM_SWEEP` | 0 | 1 deletes the seed's build units a warm build did not read, after it succeeds; remounts the box's `/work` `strictatime` |

### Files

- `rjust`, on the laptop. Leases with `up.sh --no-app`, reads `lib.sh`, stops with `down.sh`.
- `shared-box.sh`, on the box. `rjust` copies it to `~/.rjust/shared-box-<sha>.sh`, named by its
  content, so the box always runs the laptop's version and a running copy is never overwritten by
  another worktree's rjust. Calls `scripts/seed-target.py` and `source-mtimes.py` from
  `/work/oxygen-internal`.

## Crabbox's own skill and commands

Crabbox publishes a generic `crabbox` skill (crabbox.sh, "Agents"; skills-hub) and writes one with
`crabbox init`. This file replaces it here. The generic one is written for a Crabbox with a
coordinator that creates the boxes and for boxes that clone the repo, and neither holds here: the laptop
creates each box itself (the coordinator we run only records them, see "The coordinator"), and the box
cannot clone this private repo. It also triggers on any task in
a repo with a `.crabbox.yaml`, which here would be every test run.

What `crabbox init --detect` writes for this repo (run in a scratch copy, 2026-12-02): `class: beast`
(Crabbox's 192 vCPU class; the account's quota is 64), `market: spot`, `gitSeed: true`, a
`jobs.detected` that runs `pnpm install && pnpm run build && cargo test` on a bare box (a bare
`cargo test` over the workspace, which `CLAUDE.md` forbids), and a GitHub Actions workflow for a
self-hosted runner. Over an existing `.crabbox.yaml` it refuses without `--force`, and with
`--force` it replaces ours.

Its commands, checked against crabbox 0.84 on a real box:

| Use here | What for |
| ---- | ---- |
| `crabbox doctor` | Checks before anything else. Not a box command |
| `crabbox sync-plan` | What the next sync would send, by size; run it before the first sync from a new worktree |
| `--timing-json` on `crabbox run` | A final JSON line with each phase in ms (lease, ssh, sync and its steps, command, artifacts) |
| `echo CRABBOX_PHASE:<name>` in the command | Splits the command's time by name in that JSON (`commandPhases`) and the `run summary` line |
| `--emit-proof <file.md>` | Writes a "Real behavior proof" Markdown block (the command, its output, the lease) after a successful run, ready for a PR body |
| `--download <remote>=<local>`, `--download-on-failure …` | Brings a file back from the box: a JUnit report, a log, a screenshot |
| `--preflight` | Prints what the box has (git, node, pnpm, docker, sudo) before the command |
| `crabbox list --provider aws`, `inspect --id`, `status --id`, `heartbeat --id`, `extend`, `ssh --id`, `tunnel` | Lease housekeeping |

One `crabbox run` with `--no-sync` of a 3 s command took 18 s inside Crabbox and 42 s on the
laptop's clock: claiming the lease 5 s, ssh over the private network 7 s, preparing the command 12 s.

| Do not use here | Why |
| ---- | ---- |
| `crabbox warmup` on its own | No private-network key and no box limit; `up.sh` does both. A bare `--class beast` asks for 192 vCPU |
| `--full-resync`, `--fresh-sync` | Unpins the build path (Rules) |
| `--fresh-pr`, `--apply-local-patch`, `actions hydrate`, `prewarm`, `--github-runner` | Need GitHub access the box does not have |
| A bare `crabbox login`, `crabbox config set-broker` | They point the laptop at a coordinator, and a bare `login` sets the mode in which the coordinator creates the box, which ours cannot. Only `scripts/crabbox/coordinator-login.sh` does this, and only when the engineer asks for it |
| `history` and `logs` without `--source local`; `results`, `events`, `attach`, `receipt`, `pool`, `usage --scope org`, brokered `artifacts publish`, `crabbox code` | Need a coordinator that creates the boxes. Ours only records them, so these have nothing to show. `history` and `logs` do work on the laptop's own records: see "Read an earlier run back" |
| `--allow-env`, `--env-from-profile`, `--env-helper` with anything secret | No credential goes to the box (Rules). `env.allow` stays `CI` |
| `job run`, `init`, `--profile`/`--preset` | Nothing is defined for them here; the scripts are the jobs |
| desktop, `webvnc`, `vnc`, `screenshot`, `egress`, Windows, Hyper-V, Blacksmith, Cloudflare | Not part of this setup. UI is checked through the tunnel with the laptop's browser |

For a PR's Demo or timings section, add `--timing-json` and `CRABBOX_PHASE:` markers to the run you
want to report, and `--emit-proof` when the output itself is the evidence. `up.sh` and `rjust` do
not pass them yet; `up.sh` prints its own per-step seconds.

## The coordinator

Optional, and nothing in this skill depends on it. The team runs a Crabbox coordinator at
`https://crabbox.ops.oxy.tech`. An engineer who ran `scripts/crabbox/coordinator-login.sh` has every box
they lease recorded there, with its load, memory and disk shown in a portal; `scripts/crabbox/coordinator.md`
is the guide.

- It only records. The laptop still creates and deletes each box with its own AWS session, every script
  here works the same with or without it, and it holds no history of commands or their output.
- Do not sign a laptop in or out yourself. If the engineer asks, run `coordinator-login.sh` (or
  `coordinator-login.sh --undo`), never `crabbox login` or `crabbox config set-broker`.
- A `crabbox` command that prints a warning about the coordinator has not failed. It could not reach or
  was refused by the coordinator, and it carries on.
- Crabbox's other mode, in which the coordinator creates the box, is not used: a box made that way cannot
  join the private network in Crabbox 0.84.0 (infrastructure repo, `docs/crabbox.md`, "The coordinator").

## Known limits

- The first sync is now the largest step (about a minute). Crabbox sends the first sync as one tar stream only into a lease directory it has just created (29 s measured); `prepare-workdir.sh` has to run before the sync, so the sync goes through rsync file by file.
- Every sync is a full pass over the 11,400 files, changed or not (20-27 s, 5-9 s of it listing the files on the laptop). Per its docs, Crabbox skips an unchanged sync only when the directory on the box has Git metadata, and the box cannot fetch this private repo. `sync.gitSeedSource: local` would send the metadata from the laptop, together with the repo's whole history; it was not tried.
- The cache goes stale as `main` moves, and nothing rebuilds it on a schedule. `up.sh` prints a NOTE; whoever sees it runs `refresh-cache.sh`.
- Without a cache in the bucket (or without the bucket), `up.sh` says so and builds everything: 858 s measured on m8gd.2xlarge.
- The web bundle is rebuilt on every `up.sh` (20 s) and comes out with different file names each time, so `crates/server`, which embeds it, always recompiles (about 3 s).
- The build directory is on the instance's local disk. It is not remounted after a reboot, and its contents do not survive a stop. Boxes are disposable, so neither matters unless you reboot one.
- A prepared AMI was measured and rejected on 2026-11-29. A volume restored from a snapshot read at 5.5 MiB/s (33 MiB/s with 32 parallel readers) and wrote slowly too: the box took 317 s to reach a running app even after all of `target/` had been read once, and the AMI took 48 minutes to create. Crabbox cannot set the volume options that would speed that up.
- The box has 8 vCPU on purpose. The on-demand vCPU quota in oxy-playground (L-1216C47A) is 64 since 2026-11-29, which is room for about seven 8 vCPU boxes at once. A 16 vCPU box (`serverType: m8gd.4xlarge` in `.crabbox.yaml`; keep the `d`, the build directory needs the local disk) fits, but more cores do not fix a start without the cache: it only shortened the cold build by about a minute and a half, and it halves how many boxes can run. With the cache a 16 vCPU box was not measured.
- Nothing in AWS stops a fifth box or a larger one; see "Limits on boxes and cost" for what does limit them. Options that were looked at and not built: a service control policy on the account that denies `ec2:RunInstances` for other instance types, a budget for the `crabbox` tag alone (the tag first has to be activated as a cost allocation tag in the management account), and having Crabbox's coordinator create the boxes, which is the only mode in which it enforces limits ("The coordinator" says why that mode is not used).
- Spot boxes were reclaimed after 25 minutes in testing, so the config uses on-demand.
