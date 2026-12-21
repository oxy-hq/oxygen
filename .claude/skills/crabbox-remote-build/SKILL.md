---
name: crabbox-remote-build
description: Use when a heavy Rust build or a full run of the Oxy app would tie up the laptop, several agents each need their own build machine, or a failed CI run has to be reproduced. Leases an EC2 Linux arm64 box with Crabbox (oxy-playground account), restores a build cache from S3, syncs the working tree, builds and runs the app there, and shows it on the laptop. Also says which of Crabbox's own commands work here and replaces Crabbox's generic published skill, which must not be installed in this repo. Triggers on "build on a remote box", "crabbox", "crabbox init", "crabbox skill", "offload the build", "run the app remotely", "I need a second build machine", "cargo build is hogging my laptop", "reproduce this CI failure", "crabbox usage", "box-hours per person", "set up crabbox", "crabbox setup", "crabbox not working on my laptop". Not for a quick `cargo check`, and not for anything that needs a macOS binary.
---

# Build and run Oxy on a Crabbox box

Crabbox leases an EC2 Linux arm64 box in `oxy-playground` (Singapore, `ap-southeast-1`), joins it to the company's private network (Headscale) as `crabbox-<slug>`, rsyncs the working tree to it and runs commands there over SSH. A new box restores a build cache from S3 (a `target/` built from `main`), so only what differs on your tree compiles: about 3.5 minutes to a running app with a recent cache, 6 to 9 when `main` has moved on, about 15 with none. The box holds no AWS, GitHub or LLM credential.

`scripts/crabbox/README.md` is the one short page for people. Each script's header comment says why it does what it does; read it before changing a script.

## When to use it

- A cold `cargo build -p oxy-server` or a full run of the app would tie up the laptop.
- Several agents or worktrees of one developer build and test at once: `rjust` shares one box between them ("One box for all your worktrees"). Nothing caps how many boxes a person runs, but each costs money, so prefer sharing to a box each.
- A CI run failed and has to be reproduced ("A failed CI run").

Not for a quick `cargo check` or a small test run (every `crabbox run` costs about 20 s, plus 20 to 27 s when it syncs), and not for anything that needs a macOS binary.

On the box the app is started by `run-app.sh`, not `just up`: this is the remote exception to `oxy-run-and-verify`. The `/dev-login?as=<persona>` sign-in is the same; `.oxy-dev/state.json`, slot ports and `just up --llm-keys` do not exist there. The box is seeded with `--fixtures` (so `local/pulse-demo` exists) and runs Postgres only: the local Airhouse (SQL client, demo-data pages) is opt-in with `up.sh --airhouse` / `OXY_BOX_AIRHOUSE=1`, because it adds 47 to 80 s to a new box, mostly the seed loading demo data into it (the SQL client then opens on the `airhouse` connection; pick `local`); what it cannot show (model keys, org OLTP, ClickHouse) is listed in the README, "What a box shows".

## Prerequisites

Before the first box of a session, run `scripts/crabbox/setup.sh --check`. It changes nothing and opens no browser, and checks, in order, that each of these can be reached and is set up: the tools (crabbox, rsync 3, AWS CLI v2, git, python3), the private network (Tailscale signed in to `tailnet.oxy.tech`), AWS, the coordinator, and `crabbox doctor`. It ends with `Ready` and `export AWS_PROFILE=<name>` (exit 0), or with `FAIL` and the step it stopped at (exit 1).

- On `Ready`, use the profile it names: `export AWS_PROFILE=<name>` before every command below. It finds the profile by account (`618867225814`), so it may not be called `oxy-playground`. Never assume that name on a laptop.
- On `FAIL` for something that needs no browser (a missing tool, an old crabbox, the config file's mode, the coordinator mode), run `scripts/crabbox/setup.sh` without `--check`: it fixes those itself. Then `--check` again.
- On `FAIL` that needs the person (an AWS SSO, Tailscale or coordinator sign-in, or installing the Tailscale app: the output says "needs your browser" or "needs your password", with or without `--check`), ask the user to run `scripts/crabbox/setup.sh` in their own terminal. Do not run the sign-in commands it names yourself. Run `--check` again when they say it's done.
- On "cannot reach ...", the laptop's network is the problem (internet, VPN, proxy). Tell the user which address. Do not work around it.

One more prerequisite the script does not cover: only when `up.sh` asks for it, `cargo fetch` on the laptop. The box cannot fetch the private `oxy-hq` git dependencies, so they are copied from the laptop. The `oxy-private-network` skill covers the network.

Settings are in `.crabbox.yaml`. Read its comments before changing it.

**In a Claude Code cloud session** (`CLAUDE_CODE_REMOTE=true`, started from claude.ai/code or the Claude app), run `scripts/crabbox/cloud-session.sh` once before anything else. It stands in for `setup.sh`, which refuses to run there: it installs the tools, joins the private network as `tag:agent` through the session's proxy, writes the `oxy-playground` profile from the environment's narrow key, and checks the coordinator token. Then everything below works unchanged with `AWS_PROFILE=oxy-playground`. If it says the environment lacks variables, tell the user to run `scripts/crabbox/cloud-env.sh` on their laptop and paste what it copies into their environment's settings; never ask them to paste a key into the chat. The session builds what is committed: push work in progress to a branch before the VM can be reclaimed. The "laptop must stay awake" rule does not apply there.

## Start a box

```bash
export AWS_PROFILE=<the profile setup.sh printed>   # oxy-playground for most people, not all
scripts/crabbox/up.sh <slug>            # lease, restore the cache, sync, build, start the app
scripts/crabbox/up.sh --no-app <slug>   # the same without building or starting anything: builds and tests only
scripts/crabbox/up.sh --size small --no-app <slug>   # small | standard (default) | large; `up.sh --sizes` lists them
```

- Pick the size by the job, not by habit ("Pick the size by the job", below). `up.sh` prints the size, type and price before it leases. `CRABBOX_SIZE` and `--size` pick one; `CRABBOX_SERVER_TYPES` wins over both.

- One slug per agent or worktree, for example `<user>-<branch>`. Never share a slug, and never pass a new one to get around an error.
- It prints the seconds each step took, the two ways to open the app, and the stop command.
- A `NOTE` about the build cache means the box is slower, never wrong ("The build cache").
- It never refuses a box for how many already run. Ferret raises an incident when usage runs away, once its check is deployed. With the check live, lease what the work needs; until then follow "Limits and cost". Stop each box when done.
- "not signed in to the Crabbox coordinator" also leases nothing. The user runs `scripts/crabbox/coordinator-login.sh`; it needs their browser. A `NOTE` that the coordinator could not be asked is not a failure: the box is leased, and may be recorded under nobody.
- `NOTE: this laptop reaches crabbox-<slug> through a Tailscale relay` means every sync and command will be several times slower (about 1 MiB/s). The cause is the laptop's network, not the box: tell the user, and do not stop the box and lease another to get past it.
- "does not answer on the private network" means the slug's box exists and cannot be reached. It leases nothing. Check `tailscale status`.
- `CRABBOX_CACHE=none` builds everything on the box (about 15 minutes).

## Pick the size by the job

| The job | Size | Lease it with |
| ---- | ---- | ---- |
| No Rust build in it: `web-app/` tests, `tsc`, lint or a Vite build, `sdk/` and other TypeScript, docs, shell and Python tests | `small` (4 vCPU, 16 GiB, $0.31 an hour) | `up.sh --size small --no-app <slug>` |
| One change: a Rust build or tests, the app running, `demo.sh`, `ci-replay.sh` | `standard` (8 vCPU, 32 GiB, $0.63) | `up.sh <slug>`, or `RJUST_SLUG=<user>-b2 rjust ...` for a change's own box |
| Several worktrees or agents building on one box at once | `large` (16 vCPU, 32 GiB, $1.00) | `rjust`: the `<user>-shared` box, and nothing else |

- A box that already runs beats a new one of any size: when `<user>-shared` is up (`rjust status`), run the job there, whatever it is.
- One build is no faster on 16 vCPUs than on 8 ("Limits and cost"), so never pass `--size large` or `RJUST_SIZE=large` for one change's box. Do it only when the user asks, or when that one box will run three or more builds at once.
- `small` has 16 GiB: one build at a time, no release build. If the kernel kills a process for memory there, stop the box and lease `standard`; do not retry on `small`.
- A box keeps the size it was leased with. To change it: `down.sh <slug>`, then lease again.
- Why this table exists: from 2026-12-01 to 12-21, 286 of the account's 385 box-hours were 16 vCPU (`just crabbox-usage --since month`), because `rjust` leased every box `large` and the airhouse repo had one size.

## Edit loop

Edit locally, then:

```bash
crabbox run --id <slug> --no-hydrate --record-local --shell 'scripts/crabbox/rebuild-app.sh'         # add --web when web-app/ changed
crabbox run --id <slug> --no-hydrate --record-local --script scripts/crabbox/cargo.sh -- test -p oxy-authn
```

- `rebuild-app.sh` syncs, rebuilds `oxy-server` and restarts the backend in one run: about 70 s for a one-line edit. If the build fails the run exits with cargo's code and the old backend keeps serving. Postgres and its data are kept.
- Run every cargo command through `cargo.sh`, never bare `cargo`. Bare cargo misses `CARGO_PROFILE_DEV_DEBUG=0` and the mtime step, so it compiles all 1,100 crates.
- Pass `--no-sync` whenever no local file changed since the last sync.
- Stop and start the app with `--no-sync --script scripts/crabbox/stop-app.sh` and `run-app.sh`. The database survives, in the Docker volume `oxy-postgres-data`.
- `crabbox watch --id <slug> --no-hydrate --idle-exit 30m --shell -- scripts/crabbox/rebuild-app.sh` rebuilds after every save. An agent is better served by one run per edit, which returns the exit code.

### Read an earlier run back instead of running it again

`--record-local` keeps a run's output on the laptop (the last 100 runs, 30 days):

```bash
crabbox history --source local --limit 5                 # id, status, exit code, duration, command
crabbox logs run_<id> --source local --tail 100          # that run's stdout and stderr
```

- Always pass `--source local`. Without it these commands ask the coordinator, which holds no runs.
- The record keeps the command line as typed. Never pass a secret or a presigned URL to a recorded run: give that run `--record-local=false`, as `up.sh`, `refresh-cache.sh` and `verify-ci-cache.sh` do.
- `rjust` commands are not recorded.

## View and verify

- Tunnel: run `crabbox tunnel --id <slug> --local-port 3000 3000` in the background, wait for `http://127.0.0.1:3000`, then open `http://127.0.0.1:3000/dev-login?as=staff`. `/api/ready` returns success when the app is up.
- Without a tunnel: `http://<ip>:3000/dev-login?as=staff`, with the box's 100.x address that `up.sh` prints (`tailscale ip -4 crabbox-<slug>`). Never give a person the `crabbox-<slug>.tailnet.oxy.tech` name for a browser: oxy.tech sends HSTS with `includeSubDomains`, so the browser forces it onto HTTPS and fails with `ERR_SSL_PROTOCOL_ERROR`. `curl` ignores HSTS, so a curl check of the name passes while the browser fails.
- In a cloud session the two split: the session has no route to 100.x, so check the app yourself through the name (`curl http://crabbox-<slug>.tailnet.oxy.tech:3000/api/ready`, which `cloud-session.sh route` forwards; `up.sh` prints it there), and still hand the person the 100.x link. A tunnel there opens a port on the session, not on the person's device.

Anyone on the private network can sign in to a box's app without a password, so no real customer data goes on a box. No LLM keys are on the box, so chat runs fail.

## Screenshots and a recording for the pull request

```bash
scripts/crabbox/demo.sh [--video] [--as <persona>] [--no-sync] <slug> <path>...
```

- A headless Chromium on the box signs in through `/dev-login`, opens each path and writes one PNG per path, and with `--video` `flow.webm` and `flow.gif`. `crabbox run --artifact-glob` brings them back; they land in `.crabbox/demo/<slug>/` on the laptop.
- It uses the Chromium every box is leased with, so nothing is downloaded for it. The first capture on a box still installs ffmpeg, for the GIF (about 30 s). Later ones take about 25 s with `--no-sync`.
- It stops at the files. Putting them in the pull request's Demo section is the laptop's job, where `gh` is signed in: `internal-docs/pr-demos.md`, "Embedding them".
- A box needs no desktop lease for this. `crabbox artifacts collect` and `crabbox screenshot` need one (`CRABBOX_DESKTOP=1` on `up.sh`, 2.5 minutes longer to lease) and record the whole desktop, not the page.

## A failed CI run

Do not guess at a CI failure from the pull request page. Read it, then reproduce it:

```bash
scripts/crabbox/ci-replay.sh <run url or id>     # failed jobs and steps, the commands CI ran, the error lines
scripts/crabbox/ci-replay.sh <run> <slug> -- scripts/crabbox/cargo.sh <the cargo arguments CI used>
```

- The first form needs no box. The whole failed-step log is saved to `.crabbox/ci/run-<id>/failed.log`.
- The second form ends with `REPRODUCED` (exit 0) or `NOT REPRODUCED` (exit 1): the reverse of an ordinary command. After the fix, replay again to see `NOT REPRODUCED`.
- The box gets the working tree you run it from. Be on the commit that failed, and lease the box from that checkout.
- Use the narrowest command that shows the failure: `check -p <crate>` for a compile error, `nextest run -p <crate> <test>` for a test.

## The build cache

Three tarballs in `s3://oxy-playground-crabbox-cache/oxygen-internal/<id>/`: `target/` in two parts and the cargo registry and git databases. `latest.json` names the newest and the Rust version, `Cargo.lock` and private git revisions it was built from.

- CI rebuilds it on every push to `main` (`.github/workflows/crabbox-cache.yaml`). By hand: `scripts/crabbox/refresh-cache.sh`, from a clean checkout of `origin/main`, 15 to 17 minutes; an agent may run it when `up.sh` prints its `NOTE`.
- The box reads the bucket without a credential: the laptop signs one URL per object (`presign.py`, valid 15 to 30 minutes). Do not give the box an instance profile.
- The bucket is in `us-west-2` and the boxes in Singapore. The restore downloads each archive as sixteen parallel byte ranges, so it takes about a minute and finishes before the build needs it.
- With `up.sh --airhouse` the same bucket also holds `images-<key>.tar.zst` directly under `oxygen-internal/`: the three Airhouse images (`docker save | zstd`, 332 MB), written only by CI on `main` (job `images`) and `refresh-cache.sh`, never by a box. A box downloads it with one more presigned URL in the unrecorded `prepare-workdir` run and `prefetch-images.sh start` loads it (3 to 5 s); a missing or bad archive falls back to `docker pull`. It is insurance against a slow-registry day (379 to 802 s on 2026-12-11), not a speed-up: a normal pull is 6 s. The key is a hash of the three image references, so a changed reference is a new object. Without `--airhouse` nothing about it runs. Never put it in a directory under the root: `prune_old_caches` would count it as a cache.
- The cache is a starting point. Workspace changes cost seconds; a widely used dependency in `Cargo.lock` approaches a full build (11 minutes); another Rust version means the cache is not restored at all.

## Rules

- Always run `scripts/crabbox/down.sh <slug>` when done. Everything on the box is lost.
- Never copy credentials, `~/.config/gh` or `.env` files with real keys to the box. The sync sends tracked files and untracked files git does not ignore, so check `git status` for an untracked secrets file before the first sync.
- Let each `crabbox run` finish, and never run two against one box at once. A killed run makes the next one wait about 3 minutes ("waiting for reusable workspace owner").
- Never pass `--full-resync` or `--fresh-sync`: it moves the build off the restored cache, and the next build compiles everything. A box that looks stale gets `down.sh` and a new `up.sh`.
- Never run a bare `crabbox warmup`: it has no private-network key and skips the coordinator sign-in check. `up.sh` does both.
- Do not run `crabbox init` and do not install Crabbox's own published skill ("Crabbox's own commands").
- Do not touch another person's box. `crabbox list --provider aws` shows every box and its slug.
- The laptop must stay awake while a command runs. `up.sh` and `refresh-cache.sh` hold it awake; the edit-loop commands do not. After "Network is unreachable": `down.sh`, then start again.

## Limits and cost

- Sizes (Singapore, on-demand, plus about $0.03 an hour for the root volume), each falling back to the next type when AWS has no capacity: `small` m9gd.xlarge (4 vCPU, 16 GiB, $0.31; peak memory 6.3 GiB in a build from nothing with the app running, about 1.4x slower per edit than standard); `standard`, the default, m9gd.2xlarge then m8gd.2xlarge (8 vCPU, 32 GiB, $0.63); `large` c9gd.4xlarge, m9gd.4xlarge, then m9gd.2xlarge (16 vCPU, 32 GiB or 64 on m9gd.4xlarge, $1.00). A build from nothing is only about 1.5 minutes faster on 16 vCPUs than on 8, and a rebuild after an edit is no faster (4 s on both, 2026-12-04), so `large` is for several builds at once.
- No script caps how many boxes run, in the account or per person (the caps of 16 and 4 were removed on 2026-12-21). AWS itself stops at the vCPU quota: 256 on 2026-12-21, which is 32 `standard` boxes or 16 `large` ones. A box that does not fit is refused with "AWS refused the box: the account's on-demand vCPU quota"; stop one of your own or tell the user.
- The warning is an incident, not a refusal. Ferret's `crabbox-usage` check (infrastructure repo, `services/ferret/src/uptime/crabbox.ts`) reads the coordinator's records every 5 minutes and opens a Warning incident in All Quiet (`#alerts-dev`, it pages nobody) when, for two checks in a row, one person runs more than 8 boxes, the account more than 24, or the boxes use 90% or more of the vCPU quota. It closes when usage is back under. The check ships in `oxy-hq/infrastructure#2915` and watches nothing until that is merged and ferret is deployed (`gh pr view 2915 --repo oxy-hq/infrastructure --json state,mergedAt`): until then only the vCPU quota stops a runaway, so an agent keeps to 4 boxes a person, the old cap. Not counted: a box leased before the laptop signed in to the coordinator, and one that is still starting (Crabbox records a box once it answers, 1 to 4 minutes after launch).
- A box removes itself 60 minutes after the last `crabbox` command against it, 2 hours after a command that was cut off, and after 24 hours whatever happens (25 at the most).
- The account's budget is $350 a month, which leaves about 90 box-hours at the m9gd.2xlarge rate and about 60 at the c9gd.4xlarge rate. It emails; it stops nothing.
- `up.sh` tags each box it leases with `crabbox:owner` (the leaser's AWS identity, `tay@oxy.tech`) and `crabbox:slug`, from the laptop. Crabbox cannot add EC2 tags itself, and the box gets no credential to do it. A box leased before 2026-12-04, or by a bare `crabbox warmup`, has no owner tag; its `RunInstances` event in CloudTrail still names the leaser.
- Who used how much: `just crabbox-usage` (today) or `just crabbox-usage --since month --boxes`, read-only (`scripts/crabbox/usage.sh`). A box that removed itself leaves no `TerminateInstances` event, so its end is the last expiry Crabbox set, marked `estimate`; the `low` column counts it only to its last CloudTrail event. Cost Explorer shows $0 here because the bill goes to the payer account. `crabbox usage` needs the optional coordinator, so it misses everyone not signed in to it. A box leased from a cloud session shows as `cloud/<email>`, from its owner tag: the shared `crabbox-cloud-agent` key names no person.

## One box for all your worktrees (`rjust`)

One box, slug `<user>-shared`, on which every session in every worktree builds and tests: 3 to 5 sessions on one box instead of one box each. It does not run the app; use `up.sh` for that.

```bash
scripts/crabbox/rjust unit oxy-authn          # any just recipe, from any worktree or subdirectory
scripts/crabbox/rjust status                 # build slots, queue, worktree directories, disk, memory
scripts/crabbox/rjust down                   # stop the box, from any worktree
```

- `rjust` takes the same arguments as `just`, streams the output and exits with the recipe's code. `just check` and `just build-backend` always exit 0 (they end in `|| true`): read their output, or use `just unit` / `just test-crate` when the code matters.
- The first call leases the box with `up.sh --size <size> --no-app` if none runs: `large` for `<user>-shared` (any slug ending in `-shared`), so the shared box stays 16 vCPU, and `standard` for any other `RJUST_SLUG`, one change's own box. `RJUST_SIZE` picks another. It refuses to lease from a worktree whose `scripts/crabbox/`, `.crabbox.yaml` or `scripts/seed-target.py` differ from `origin/main` (`RJUST_LEASE_FROM_WORKTREE=1` overrides), and it never leases a second box while one with that slug runs.
- Each worktree syncs into its own directory, `/work/wt/<worktree>-<hash8>`, made as a copy of `/work/oxygen-internal` (where the build cache was restored), so its first build compiles only what differs.
- At most `RJUST_BUILD_SLOTS` recipes build at once on the box; the others wait and print that they are waiting. The default, `auto`, lets the box size it: 3 on a `c9gd.4xlarge`, 2 on an `m9gd.2xlarge` (`(vCPUs + 4) / 6`, at most one per 10 GiB; `shared-box.sh`, "BUILD SLOTS").
- The box has a 16 GB swap file on its local disk (`/work/swapfile`, `vm.swappiness=10`), turned on before each recipe if it is not on, so a link peak over 32 GiB spills to swap instead of being killed. It is a safety net, not room for more slots. When a recipe fails and the kernel killed a process for memory meanwhile, `rjust` says so; the failure is the box's memory, not the code. `rjust status` shows the swap.
- Do not run `crabbox run`, `rebuild-app.sh` or `cargo.sh` against the shared box. They sync into `/work/oxygen-internal`, which every new worktree directory is copied from, and they build outside the slots.
- `rjust` sends a `crabbox heartbeat` while a recipe runs, because plain ssh does not count as use. It cannot extend the box's maximum life: 24 hours for every box. When the box goes, the next `rjust` leases a new one and each worktree's first build there is slower once.
- `just wt-release` removes that worktree's directory on the box (`rjust forget`). Before seeding a new directory, rjust removes only directories of worktrees no longer in use (gone, or released slots) that ran no recipe in the last 2 hours; if `/work` is still over budget it refuses to seed rather than remove an active one.
- `rjust warm-seed` rebuilds `/work/oxygen-internal` at `origin/main` with `just test-build`, so new worktree directories start from a current build that holds the test units. After every recipe, `rjust` runs it in the background when `origin/main` has moved past the seed (`RJUST_WARM_SEED=1`, the default; `0` turns it off). A warm queues for a build slot like any recipe (at `nice 10`); a new directory is cloned from the last settled seed (`/work/rjust/settled`, which the warm refreshes after each build), so on an XFS box with a settled copy it never waits for a warm build (on ext4, or before the first warm, it waits for one in progress); and a recipe in an existing directory never waits on it except for a slot. After each warm build, before the settled copy is published, the warm deletes from the seed the build units it did not read and each crate's incremental caches from builds older than its newest (`RJUST_WARM_SWEEP=0` keeps them), so the seed holds the latest build only. A unit only another recipe uses (`just check`'s metadata-only units) is rebuilt once in a new directory. The seed carries a stand-in `web-app/dist/index.html` built in, so clones do not rebuild `oxy-server` for it. The shared box lives 24 hours (`ttl` and `maxTTL` in `.crabbox.yaml`; heartbeats never extend it), and `rjust` warns when less than 30 minutes remain.

| Variable | Default | What |
| ---- | ---- | ---- |
| `RJUST_SLUG` | `<user>-shared` | which box |
| `RJUST_SIZE` | `large` for a slug ending in `-shared`, else `standard` | the size of a box `rjust` leases; a running box keeps its size |
| `RJUST_BUILD_SLOTS` | `auto` | recipes building at once (3 on 16 vCPUs, 2 on 8) |
| `RJUST_MIN_FREE_GB` | 60 | warn below this much free disk |
| `RJUST_DISK_BUDGET_GB`, `RJUST_IDLE_DAYS`, `RJUST_GC_MIN_IDLE_HOURS` | auto (68% of `/work`: 300 GB on m9gd.2xlarge, about 645 on c9gd.4xlarge), 3, 2 | when directories of worktrees no longer in use are removed |
| `RJUST_DRY_RUN` | unset | `1` prints the sync and run commands and touches nothing |
| `RJUST_WARM_SEED`, `RJUST_WARM_RECIPE`, `RJUST_WARM_SWEEP` | 1, `test-build`, 1 | `warm-seed` settings; the header of `rjust` explains them |

## Several boxes for parallel changes

One shared box builds 3 recipes at once; a fourth waits for a slot. When the user asks for several changes in parallel and for more than one box (or says to use the maximum), give each change its own box instead of queueing them on `<user>-shared`:

```bash
RJUST_SLUG=<user>-b2 scripts/crabbox/rjust unit oxy-authn   # from that change's worktree, every time
RJUST_SLUG=<user>-b2 scripts/crabbox/rjust down             # when that change is done
```

- **How many.** One per change: `<user>-shared` plus `<user>-b2`, `-b3`, and so on. Nothing caps the count, but past 8 boxes for one person ferret opens an incident, so beyond that build on `<user>-shared` beside the first ("Limits and cost" has the lower number that holds until ferret's check is deployed). Lease a box when a change has its first build to run, not ahead of it.
- **One worktree, one slug.** Pass the same `RJUST_SLUG` on every call from that worktree (a subagent's brief names its slug). A call without it syncs the worktree to `<user>-shared` and builds it there from the seed again.
- **Size.** A box under another slug is `standard` (8 vCPU, 2 build slots): one change builds on it, and one build gains nothing from 16 vCPUs. Only `<user>-shared` is `large`. Thirty-two `standard` boxes are the account's whole on-demand vCPU quota (256 on 2026-12-21), and the next engineer's lease is refused once it is used up. Before the fifth, run `just crabbox-usage --boxes`; when others have many boxes up, queue the rest on the shared box.
- **First build.** On a box under another slug, the first build in each worktree starts from the restored cache, as on any new box.
- **Stop each one.** `RJUST_SLUG=<slug> scripts/crabbox/rjust down` for every slug you leased, as soon as its change is pushed; four `standard` boxes cost about $2.50 an hour. List what is still up with `just crabbox-usage --boxes` before you end the task, and tell the user which you left running and why.
- Without that request, stay on the one shared box: it is the default, and extra boxes spend the user's budget.

## Crabbox's own commands

Crabbox's generic `crabbox` skill and `crabbox init` assume a coordinator that creates the boxes and a box that can clone the repo. Neither holds here, and `crabbox init --force` would replace our `.crabbox.yaml`. This file replaces that skill.

| Use here | What for |
| ---- | ---- |
| `crabbox doctor` | Checks before anything else |
| `crabbox sync-plan` | What the next sync would send, by size |
| `crabbox list --provider aws`, `inspect --id`, `status --id`, `ssh --id`, `tunnel` | Looking at a box. `ssh --id` prints the `ssh` command |
| `--timing-json`, `echo CRABBOX_PHASE:<name>` | A final JSON line with each phase in ms, split by the names you echo |
| `--emit-proof <file.md>` | A Markdown block with the command and its output, for a pull request body |
| `--download <remote>=<local>` | Brings a file back from the box |

| Do not use here | Why |
| ---- | ---- |
| `crabbox warmup` on its own, `--full-resync`, `--fresh-sync`, `init` | See "Rules" |
| A bare `crabbox login`, `crabbox config set-broker` | Only `scripts/crabbox/coordinator-login.sh` does this ("The coordinator") |
| `history` and `logs` without `--source local`; `results`, `events`, `attach`, `usage --scope org` | Need a coordinator that creates the boxes. Ours only records them |
| `--fresh-pr`, `--apply-local-patch`, `actions hydrate`, `--github-runner` | Need GitHub access the box does not have |
| `--allow-env`, `--env-from-profile`, `--env-helper` with anything secret | No credential goes to the box |
| `crabbox cache stats`, `cache warm`, `cache purge` | In 0.84.0 they connect to the box's public address, not the private network: on 2026-12-04 they waited 68 s and failed, even from the laptop that had just leased the box. With `--reclaim` they first move the lease's claim to the current checkout. Nothing on a box needs them ("Known limits") |
| `--cache-volume`, `cache.volumes` | The AWS provider has no cache volumes: nothing but the S3 build cache outlives a box |
| desktop, `vnc`, `screenshot` | Off unless the box was leased with a desktop (`CRABBOX_DESKTOP=1` on `up.sh`). For a picture of the app use `demo.sh`, which needs none |
| `job run`, `--profile`, `--code` | Not set up here |

## Browser on the box

For screenshots or a recording of the app for a pull request, use `demo.sh` ("Screenshots and a recording for the pull request"). It drives the same Chromium as below, through Playwright. This section is for anything else that needs a browser on the box.

`.crabbox.yaml` has `browser: true`, so every box gets Chromium (Crabbox's `browser` capability, which is chosen when the box is leased; a box leased without it cannot gain it). On Ubuntu 26.04 arm64, Google Chrome is not published, so Crabbox installs the Chromium snap (158.0.8127.88 on 2026-12-04): about 15 to 17 s more per lease (warmup 106 s and 108 s against 91 s: two leases with it, one without, on `m9gd.2xlarge`). It is headless only: there is no display.

`/var/lib/crabbox/browser.env` sets `BROWSER` and `CHROME_BIN` to the wrapper `/usr/local/bin/crabbox-browser`. The snap cannot write to hidden directories, so give it a profile and an output file under `$HOME`, not under the workdir or `~/.cache`. For example, one page saved as a PNG by hand and brought back to the laptop:

```bash
crabbox run --id <slug> --no-hydrate --no-sync --download '/home/crabbox/shot.png=shot.png' --shell '
  . /var/lib/crabbox/browser.env; export CRABBOX_BROWSER_PROFILE=$HOME/browser-profile
  "$BROWSER" --headless --no-sandbox --disable-gpu --hide-scrollbars --window-size=1440,900 \
    --virtual-time-budget=15000 --screenshot=$HOME/shot.png "http://127.0.0.1:3000/dev-login?as=staff"'
```

`/dev-login?as=staff` signs in and lands on the home page. The app must be running (`up.sh <slug>`, not `--no-app`).

## The coordinator

Required to lease a box: ferret counts each person's boxes by its records ("Limits and cost"), so `up.sh` refuses a laptop that is not signed in. An engineer signs in once with `scripts/crabbox/coordinator-login.sh` (GitHub, an `oxy-hq` member); each box they lease is then recorded under that GitHub account and listed at `https://crabbox.ops.oxy.tech` with its load, memory and disk.

- It only records. The laptop still creates and deletes each box, and the coordinator holds no history of commands or their output.
- Do not sign a laptop in or out yourself. If the engineer asks, run `coordinator-login.sh` (or `coordinator-login.sh --undo`), never `crabbox login` or `crabbox config set-broker`.
- A warning or a `NOTE` about the coordinator is not a failure. The command carries on: an outage of the coordinator stops nobody.

## Known limits

- Every sync is a full pass over the tree, changed or not (20 to 27 s), and the first one takes about a minute.
- The web bundle is rebuilt on every `up.sh` (20 s), so `crates/server`, which embeds it, always recompiles.
- The build directory is on the instance's local disk and does not survive a reboot or a stop.
- Crabbox's cache controls save no time here (`cache:` in `.crabbox.yaml`). Measured 2026-12-04 on an m9gd.2xlarge: `pnpm install` 3.4 s on a new box, 0.3 s on a later run, 1.4 s from the store alone; the Postgres image pull 4.1 s, in the background. pnpm keeps its store (1.1 GB) in `/work/oxygen-internal/.pnpm-store` on the local disk, which the sync leaves alone. Do not move it to Crabbox's `/var/cache/crabbox/pnpm`: that is on the root volume, where an install from the store took 19 s with a cold page cache, against 2.0 s.
- The `large` size (16 vCPUs) exists since 2026-12-03. A 16 vCPU box shortened a cold build by only about a minute and a half, but the box `rjust` shares is CPU-bound by its queue, not by one build: with 4 to 5 agents, builds waited 2 to 8.5 minutes for one of an 8 vCPU box's 2 slots. It halves how many boxes fit in the quota.
- Spot boxes were reclaimed after 25 minutes in testing, so the config uses on-demand.
- A lease can take 20 minutes, not 2. On 2026-12-03 two leases in a row of one slug, each started right after `down.sh` of the slug's previous box, waited for a first box that never opened SSH (22 and 2222 closed) before Crabbox retried with a new one: warmup 1,304 s and 1,284 s, against 100 s for that slug's first lease that day. The cause was not found; a stale private-network node still holding `crabbox-<slug>` is a guess. The rest of that `up.sh` took 274 s: prepare 41 s, sync 52 s, cache restore 71 s in the background, `pnpm install` 4 s, web build 16 s, cargo 118 s (`Cargo.lock` ahead of the cache), app start and seed 3 s.
