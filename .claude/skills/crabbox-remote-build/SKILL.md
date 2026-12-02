---
name: crabbox-remote-build
description: Use when a heavy Rust build or a full run of the Oxy app would tie up the laptop, or several agents each need their own build machine. Leases an EC2 Linux arm64 box with Crabbox (oxy-playground account), restores a build cache from S3, syncs the working tree, builds and runs the app there, and shows it on the laptop through an SSH tunnel. Triggers on "build on a remote box", "crabbox", "offload the build", "run the app remotely", "I need a second build machine", "cargo build is hogging my laptop". Not for a quick `cargo check`, and not for anything that needs a macOS binary.
---

# Build and run Oxy on a Crabbox box

Crabbox leases an EC2 box, rsyncs the local working tree to it, and runs commands there over SSH. The app listens on port 3000 on the box and is reached through `crabbox tunnel`, or, from a laptop on the company's private network, at the box's private address (see "View and verify"). The box holds no credentials.

A new box restores a build cache from S3: a `target/` built from `main` and the cargo registry and git databases. Only what differs on your tree is compiled, so a fresh box reaches a running app in about 3.5 minutes instead of 15 when the cache is recent, and in 6 to 9 minutes when `main` has moved on since it was built (see "Timings").

`scripts/crabbox/README.md` is the short version of this file for people: setup, one session, cost, and what to do when something fails.

## When to use it

- A cold `cargo build -p oxy-server` or a full run of the app would tie up the laptop.
- Several agents work in parallel and each needs its own build machine.

This is the remote exception to `oxy-run-and-verify`'s "`just up`, not hand-started servers" rule. `just up` needs the local machine, so on the box the app is started by `run-app.sh`. On the laptop, `oxy-run-and-verify` still applies. Its local-only parts (`.oxy-dev/state.json`, slot ports, `just up --llm-keys`) do not hold on the box; the `/dev-login?as=<persona>` sign-in is the same.

## When not to use it

- A quick `cargo check` or a small test run: sync and lease overhead is larger than the saving.
- Anything that needs a macOS binary. The box is Linux arm64.

## Prerequisites

1. `brew install openclaw/tap/crabbox`
2. `brew install rsync`. With macOS's built-in rsync a sync with nothing changed took 35-58 s; with rsync 3 it takes 20-27 s.
3. `aws sso login --profile oxy-playground`, then `export AWS_PROFILE=oxy-playground`. Every crabbox command needs it (direct mode uses your AWS SSO login), and `up.sh` uses it to read the cache bucket.
4. Only when your `Cargo.lock` names a different revision of a private git dependency (oxy-hq/airform, airlayer, airway-internal, snowflake-rs) than the cache, or there is no cache: `cargo fetch` has been run on the laptop, so they are in `~/.cargo/git/db`. The box cannot fetch them, so `seed-cargo-git.sh` copies them from there.

Settings live in `.crabbox.yaml` (m8gd.2xlarge, on-demand, us-west-2, `crates/server/dist` re-included in the sync). Read its comments before changing it.

## One-command path

```bash
export AWS_PROFILE=oxy-playground
scripts/crabbox/up.sh <slug>
```

It runs warmup, then `prepare-workdir.sh` (pins the build path and starts the cache restore and the toolchain install in the background), then one run that syncs the tree and runs `setup-box.sh`, `build-app.sh` and `run-app.sh`. It prints the seconds each step took, then the tunnel and stop commands. If the lease already exists it skips warmup. On a failure it prints the stop command.

It prints a NOTE when the cache does not match your tree: another Rust version (the cache is not restored), another `Cargo.lock`, or a private git dependency the cache lacks (it then runs `seed-cargo-git.sh`). A NOTE means the box is slower, never wrong: see "The build cache".

`CRABBOX_CACHE=none scripts/crabbox/up.sh <slug>` builds everything on the box (about 15 minutes).

For a slug that has no box yet, `up.sh` first counts the Crabbox boxes running in the account and exits 1 without leasing when there are already `CRABBOX_MAX_BOXES` (4). It prints their slugs. Do not raise the limit to get past it: stop a box of your own that you no longer need, or tell the user. See "Limits on boxes and cost".

## Edit loop

Edit locally, then:

```bash
crabbox run --id <slug> --no-hydrate --shell 'scripts/crabbox/rebuild-app.sh'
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
crabbox run --id <slug> --no-hydrate --script scripts/crabbox/cargo.sh -- test -p oxy-auth
```

Bare cargo is correct but slow: it misses `CARGO_PROFILE_DEV_DEBUG=0`, so it shares nothing with the artifacts on the box and compiles all 1,100 crates, and it skips the mtime step below, so after any sync it rebuilds every workspace crate (311 s measured).

Every command that syncs costs 20-27 s even when nothing changed. Pass `--no-sync` whenever no local file changed since the last sync.

To stop the app, or to start it again on an empty database, run `stop-app.sh` (it removes the Postgres container) and `run-app.sh`, each with `crabbox run --id <slug> --no-hydrate --no-sync --script scripts/crabbox/<name>`.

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

## View and verify

1. Run `crabbox tunnel --id <slug> --local-port 3000 3000` in the background (it stays in the foreground). Wait for the line `http://127.0.0.1:3000`.
2. Open `http://127.0.0.1:3000/dev-login?as=staff` in a browser tool. The tunnel makes requests arrive from 127.0.0.1, so dev sign-in works.
3. Check `http://127.0.0.1:3000/api/ready` returns success.

Second way, without the tunnel: `run-app.sh` prints a private URL, `http://<the box's private IPv4 address>:3000/dev-login?as=staff`. It works only when the laptop has the Tailscale app joined to `https://headscale.ops.oxy.tech` and the subnet router in `oxy-playground` is running. Check before using it: `tailscale status` must list a device named `oxy-playground-router`. If the command is missing, reports that Tailscale is stopped, or does not list the router, use the tunnel, which always works. Do not join the network on the user's behalf (it needs their Google sign-in) and do not pass `--tailscale` to `crabbox`: Headscale 0.29 refuses the way Crabbox registers a box. Setup for people is in `scripts/crabbox/README.md`, "Open the app over the private network".

`run-app.sh` sets `OXY_DEV_LOGIN_EMAILS` to the global admins plus the persona emails, unless the caller set it (set-but-empty is treated as unset). The server serves the list it infers from `OXY_GLOBAL_ADMINS` to loopback requests only, and the private URL's requests come from the subnet router's address, so the list has to be typed. Consequence: anyone on the private network who can reach port 3000 can sign in without a password and sees the box's demo data. No LLM keys are on the box, so chat runs fail.

## Why the scripts do what they do

Three things decide whether cargo reuses the restored artifacts and how fast they arrive. All were measured on 2026-11-29 and 2026-11-30; do not remove one without measuring again.

- **The build path is fixed.** Crabbox puts the tree at `/work/crabbox/<lease>/oxygen-internal`, which differs on every box, and rustc's incremental caches are tied to the absolute path. A one-line edit in `crates/core` rebuilt its 35 dependent crates in 21 s at the path the artifacts were built at and in 202 s at another path. `prepare-workdir.sh` makes the lease directory a symlink to `/work/oxygen-internal` before the first sync; cargo sees the real path.
- **Source mtimes follow content.** Cargo compares source mtimes with artifact mtimes, and every sync stamps the files with the laptop's mtimes. Left alone, cargo either rebuilds every workspace crate (files newer than the cache) or skips a crate that changed (a file edited before the cache was built). `cargo.sh` runs `source-mtimes.py apply` first: a file whose content matches what was last built gets that mtime back, a file that differs gets the current time. It takes 1 s.
- **The build path is on local NVMe.** The root volume is gp3 at 125 MB/s, so restoring 16 GB onto it takes over two minutes. `prepare-workdir.sh` formats the instance's local disk and mounts it at the build path. On an instance type without one it uses the root volume and the restore is slower.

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
- Always run `scripts/crabbox/down.sh <slug>` when done. A forgotten box costs $0.48 an hour until it removes itself, which is 1 to 2 hours after the last command and 5 hours after its launch at the latest ("Limits on boxes and cost"), and until then it takes one of the account's four places.
- Never copy credentials, `~/.config/gh`, or `.env` files with real keys to the box. The sync sends tracked files and untracked files that git does not ignore; gitignored files such as `.env` stay on the laptop (checked 2026-11-30 with `crabbox sync-plan`). An untracked secrets file that is not gitignored would be sent, so check `git status` before the first sync.
- `down.sh` also runs `crabbox cleanup`, which covers the whole account but skips running boxes (checked 2026-11-30 with `--dry-run` while another agent's box was up), so it does not stop another agent's live box.
- The laptop has to stay awake while a command runs on the box. `up.sh` and `refresh-cache.sh` hold it awake themselves on macOS (`caffeinate`); the edit-loop commands do not. If it sleeps mid-command, the command fails with "Network is unreachable" and the box keeps running: stop it with `down.sh` and start again.
- The box is disposable. Everything on it is lost on stop.
- Let each `crabbox run` finish, and never run two against one lease at the same time. If the local crabbox process is killed mid-command, the next command on that lease waits about 3 minutes ("waiting for reusable workspace owner") before it runs.

## Limits on boxes and cost

A box is an m8gd.2xlarge at $0.461 an hour on demand in us-west-2 (AWS price list, 2026-12-01), about $0.48 with its 200 GB gp3 root volume. Checked on real boxes on 2026-12-01 unless a row says otherwise:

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
- Crabbox has limits on active leases and on monthly spend, per person and for everyone, only with its coordinator, which is not deployed. In direct mode, which this setup uses, it has none.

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

## Known limits

- The first sync is now the largest step (about a minute). Crabbox sends the first sync as one tar stream only into a lease directory it has just created (29 s measured); `prepare-workdir.sh` has to run before the sync, so the sync goes through rsync file by file.
- Every sync is a full pass over the 11,400 files, changed or not (20-27 s, 5-9 s of it listing the files on the laptop). Per its docs, Crabbox skips an unchanged sync only when the directory on the box has Git metadata, and the box cannot fetch this private repo. `sync.gitSeedSource: local` would send the metadata from the laptop, together with the repo's whole history; it was not tried.
- The cache goes stale as `main` moves, and nothing rebuilds it on a schedule. `up.sh` prints a NOTE; whoever sees it runs `refresh-cache.sh`.
- Without a cache in the bucket (or without the bucket), `up.sh` says so and builds everything: 858 s measured on m8gd.2xlarge.
- The web bundle is rebuilt on every `up.sh` (20 s) and comes out with different file names each time, so `crates/server`, which embeds it, always recompiles (about 3 s).
- The build directory is on the instance's local disk. It is not remounted after a reboot, and its contents do not survive a stop. Boxes are disposable, so neither matters unless you reboot one.
- A prepared AMI was measured and rejected on 2026-11-29. A volume restored from a snapshot read at 5.5 MiB/s (33 MiB/s with 32 parallel readers) and wrote slowly too: the box took 317 s to reach a running app even after all of `target/` had been read once, and the AMI took 48 minutes to create. Crabbox cannot set the volume options that would speed that up.
- The box has 8 vCPU on purpose. The on-demand vCPU quota in oxy-playground (L-1216C47A) is 64 since 2026-11-29, which is room for about seven 8 vCPU boxes at once. A 16 vCPU box (`serverType: m8gd.4xlarge` in `.crabbox.yaml`; keep the `d`, the build directory needs the local disk) fits, but more cores do not fix a start without the cache: it only shortened the cold build by about a minute and a half, and it halves how many boxes can run. With the cache a 16 vCPU box was not measured.
- Nothing in AWS stops a fifth box or a larger one; see "Limits on boxes and cost" for what does limit them. Options that were looked at and not built: a service control policy on the account that denies `ec2:RunInstances` for other instance types, a budget for the `crabbox` tag alone (the tag first has to be activated as a cost allocation tag in the management account), and Crabbox's coordinator.
- Spot boxes were reclaimed after 25 minutes in testing, so the config uses on-demand.
