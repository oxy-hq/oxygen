# Crabbox: build and run Oxy on a remote box

[Crabbox](https://crabbox.sh) leases a Linux arm64 box in the `oxy-playground` AWS account (Singapore), copies your
working tree to it (uncommitted changes included) and builds and runs the app there. Use it for a cold
build, a full run of the app, or a failed CI run. Not for a quick `cargo check`.

## Set up once

```bash
scripts/crabbox/setup.sh            # installs what is missing, opens each sign-in in your browser
scripts/crabbox/setup.sh --check    # changes nothing; says what is missing (exit 1) or "Ready"
```

It walks five steps: tools, private network, AWS, coordinator, `crabbox doctor`. Each step first checks
it can reach what it needs (Homebrew, the network's control server, AWS, the coordinator), and the run
stops at the first step that is still not right, saying what to do. Run it again until it says `Ready`,
then put the `export AWS_PROFILE=...` line it prints in your shell's startup file. On Linux it installs
nothing, and says what to install.

- **AWS.** Account `618867225814`, role `AdministratorAccess`, region `us-west-2`, start URL
  `https://oxy-tech.awsapps.com/start`. The script finds your profile for that account whatever you called
  it (or takes `--profile <name>`), and writes one named `oxy-playground` only when you have none. Every
  command needs `AWS_PROFILE` set to it.
- **Private network (Tailscale).** Boxes are reached only there. Install the
  [Tailscale app](https://tailscale.com/download), 1.104.4 or newer, and sign in with your `oxy.tech`
  Google account.
- **Coordinator.** Sign in with GitHub (an `oxy-hq` member). It records each box you lease under that
  account, which is how ferret counts each person's boxes, and shows your boxes at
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

Claude runs `scripts/crabbox/setup.sh --check` first. It cannot do the sign-ins for you, because they need
your browser: when one is missing, it asks you to run `scripts/crabbox/setup.sh` in your terminal.

## From claude.ai/code, with no laptop

A Claude Code cloud session (claude.ai/code, or the Code tab of the Claude app) leases and drives boxes the
same way, so you can ask from a browser or a phone and close the laptop. Once, after "Set up once":

```bash
AWS_PROFILE=oxy-playground scripts/crabbox/cloud-env.sh   # copies 6 variables to the clipboard, prints none
```

Paste them into claude.ai/code → your environment's settings → Environment variables. Use an environment of
your own: it holds your coordinator token, and anyone who can use an environment can read its variables.
Network access: Full. Then ask as above in a cloud session on this repo; Claude runs
`scripts/crabbox/cloud-session.sh` first, which joins the private network as `tag:agent` (boxes only) and
leases with a key that can touch only what Crabbox creates. Your boxes count toward your four.

The cloud session builds what is committed and pushed: it has no copy of your laptop's uncommitted work.

## By hand

Pick a slug that is yours alone, for example `<name>-<branch>`. One slug is one box.

```bash
scripts/crabbox/up.sh <slug>                  # lease, build, start the app; 3 to 9 minutes without the Airhouse pull (see below); prints the URL
scripts/crabbox/up.sh --size small --no-app <slug>   # another size (see "Box sizes"); up.sh --sizes lists them
crabbox run --id <slug> --no-hydrate --shell 'scripts/crabbox/rebuild-app.sh'            # after an edit
crabbox run --id <slug> --no-hydrate --script scripts/crabbox/cargo.sh -- test -p <crate>
scripts/crabbox/ci-replay.sh <run url>        # what failed in a CI run, and how to replay it on the box
scripts/crabbox/demo.sh --video <slug> /admin  # screenshots and a recording of the app, into .crabbox/demo/<slug>/
scripts/crabbox/down.sh <slug>                # stop it; everything on the box is lost
```

Every box has headless Chromium (`$BROWSER`, about 15 to 17 s more per lease). For screenshots of the app use `demo.sh` above; the skill's "Browser on the box" covers other uses.

Open the app at the address `up.sh` prints, `http://<box's 100.x address>:3000/dev-login?as=staff`
(`tailscale ip -4 crabbox-<slug>` gives it). Not `crabbox-<slug>.tailnet.oxy.tech`: oxy.tech's HSTS covers
its subdomains, so a browser forces that name onto HTTPS and the app answers only HTTP. Run cargo on the box
only through `cargo.sh`; bare `cargo` rebuilds everything.

For a shell on the box, `crabbox ssh --id <slug>` prints the `ssh` command to run. An open ssh session
does not count as use, so the box can still remove itself while you are in it.

## What a box shows

`run-app.sh` seeds the same demo data as `just up`, minus the model keys: the seven orgs and their people,
the fixture app `local/pulse-demo` (five releases, invocations, vitals, audit rows, a schedule), the
`oxy-starter` apps and three chat threads. It does not start the Airhouse unless you ask, so the SQL client and the
pages that read the demo data are empty. Ask with `up.sh --airhouse <slug>` (or `OXY_BOX_AIRHOUSE=1` in front of
`run-app.sh` or `rebuild-app.sh`): `build-app.sh` then pulls the images in the background (`prefetch-images.sh`, names
read from `crates/composition/commands/src/docker/airhouse.rs`), `run-app.sh` waits up to 240 s and runs `oxy start --db-only`,
and a failed pull falls back to Postgres only. The images are public on `ghcr.io`: no registry login. The cost, measured
on m9gd.2xlarge boxes on 2026-12-13: `up.sh --airhouse` took 47 and 80 s longer than the default on two new boxes.
Almost all of it is the seed loading the demo data into the Airhouse (about 90 s against 2 s); the image pull took
12 and 41 s and finished inside the build. On 2026-12-11 the same pull took 379, 530 and 802 s on three boxes and
24 s on a fourth; the cause was not found and it has not happened since, so a box can still be slow on a bad day
(`prefetch: pulled in <n>s` in the output says how long it took). That, and the extra minute, is why it stays
opt-in. Once it runs, the SQL client opens on the `airhouse` connection (the example config's, which needs an
`AIRHOUSE_PASSWORD` a box does not have): pick `local` before the first query.

**The images in the S3 build cache: insurance, not a speed-up.** With `--airhouse`, `up.sh` also hands the box
`s3://oxy-playground-crabbox-cache/oxygen-internal/images-<key>.tar.zst` (332 MB: the three images as `docker save | zstd`),
one more presigned GET in the same unrecorded `prepare-workdir` run, downloaded in sixteen byte ranges while the tree
syncs. `prefetch-images.sh start` loads it (`docker load`, 3 to 5 s) and pulls only what is still missing, so a missing,
partial or corrupt archive, a failed download or a failed load costs the pull and nothing else. Measured, a pull is
6 s on a good day, so on a normal day the archive saves nothing and costs nothing; it is for a day like 2026-12-11.
The key is `prefetch-images.sh key`: twelve hex digits of the three references and `arm64`, read by the same code that
`prefetch-images.sh names` prints, so changing a reference in `airhouse.rs` or `docker.rs` is a different object and
no box loads a stale one. Pinned today: `ghcr.io/oxy-hq/airhouse:0.1.51`, MinIO by digest, `postgres:18-alpine`.
`postgres:18-alpine` is a moving tag: an archive older than a Postgres 18 patch release holds the older image, and
`oxy start` pulls the difference as it always did. Only CI on `main` (the `images` job of `crabbox-cache.yaml`) and
`refresh-cache.sh` write it, through `images-archive.sh`; a box started by `up.sh` never does, because it would let any
branch's box write what every later box loads. It is a plain object under the cache root, never a directory, so
`prune_old_caches` skips it as it skips `latest.json`; `images-archive.sh` keeps the three newest and the current key.
Without `--airhouse` nothing changes: no S3 call, no URL, no download. The archive works only on Docker's containerd image
store (the default on these boxes): `docker save` keeps no name for MinIO, which is pinned by digest, so after a load
`prefetch-images.sh` gives it its name back with `ctr -n moby images tag`; without that `docker create` of the exact
reference finds nothing. Tested with the registries pointed at 127.0.0.1: all three references resolve and the
Airhouse starts (`scripts/crabbox/images-archive.test.sh`).

`oxy dev seed --check` prints which pages have rows and which are empty on purpose, with the reason for each;
`run-app.sh` runs it after the seed. What a box cannot show, because showing it needs a credential or a store
a box does not have:

- **Chat runs and anything that calls a model** (the agents, the Agentic analytics runs, a fixture's real
  model calls): the box holds no model key.
- **Org OLTP** (notifications, an app's records, the console's Data tab): no org has an OLTP store.
- **ClickHouse** (the Traces console): not started.

A PR that adds a page or a panel adds rows for it to the seed (`crates/composition/commands/src/dev/seed/`) and a line to
its manifest (`manifest.rs`), or a `not_seeded` line there that says why. Nothing fails a PR for skipping
this; `--check` fails only when a page the manifest says is seeded has no rows.

## Box sizes

Pick the size by the job. One build alone is no faster on 16 vCPUs than on 8; extra vCPUs only help when
several builds run at once, so `large` is for the box `rjust` shares and nothing else. `rjust` picks for
you: `large` for `<user>-shared`, `standard` for a box under any other `RJUST_SLUG` (`RJUST_SIZE` overrides).

| Size | For | Type | vCPU | GiB | $/hour |
| ---- | ---- | ---- | ---- | ---- | ---- |
| `small` | Work with no Rust build in it: web-app tests, `tsc`, lint, a Vite build, docs, shell tests; about 1.4x slower per Rust edit than `standard`; not for several builds at once or release builds | m9gd.xlarge | 4 | 16 | 0.31 |
| `standard` (default) | One change: a Rust build or tests, the app running, a demo, a CI replay | m9gd.2xlarge | 8 | 32 | 0.63 |
| `large` | Several builds at once on one box (the box `rjust` shares between worktrees) | c9gd.4xlarge | 16 | 32 | 1.00 |

Pick one with `up.sh --size <name>` or `CRABBOX_SIZE=<name>`; `up.sh --sizes` prints this table with when to use
each. `CRABBOX_SERVER_TYPES="<type> ..."` names exact instance types and wins over both. Each size lists
one or two more types that `up.sh` falls back to when AWS has no capacity. Prices are Singapore on-demand
per hour, plus about $0.03 for the root volume. No script caps how many boxes you run. Ferret
opens a Warning incident in All Quiet (`#alerts-dev`, it pages nobody) when one person runs more than 8
boxes, the account more than 24, or the boxes use 90% of the AWS vCPU quota (256). That check is `oxy-hq/infrastructure#2915`; until it is deployed nothing warns. A box removes itself 60 minutes after the last `crabbox` command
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
| `AWS refused the box: the account's on-demand vCPU quota` | The running boxes use all 256 vCPUs. Stop one of yours, or ask the owner of an old one (`crabbox list --provider aws`) |
| `not signed in to the Crabbox coordinator` | `scripts/crabbox/coordinator-login.sh` |
| `Network is unreachable` mid-command | The laptop slept. `down.sh <slug>`, then `up.sh` again |
| `ERROR: Node step: ...` in the setup output | Node or pnpm did not install, usually an apt mirror outage. Run `up.sh <slug>` again; it reruns the setup on the same box |
| The box seems stale | `down.sh <slug>`, then `up.sh` again. Never `crabbox run --full-resync` |
| `NOTE: this laptop reaches crabbox-<slug> through a Tailscale relay` | Syncs will be slow (about 1 MiB/s). Try another network, or turn on UPnP or NAT-PMP on your router |
| `waiting for the stopped box crabbox-<slug> to leave the private network` | Headscale keeps a stopped box's name for about 6 minutes. Wait, or use another slug (`CRABBOX_STALE_NAME_WAIT=<seconds>` sets the limit) |
| A warning or a `NOTE` about the coordinator | Not a failure. The command carries on |
