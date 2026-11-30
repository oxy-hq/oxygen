---
name: crabbox-remote-build
description: Use when a heavy Rust build or a full run of the Oxy app would tie up the laptop, or several agents each need their own build machine. Leases an EC2 Linux arm64 box with Crabbox (oxy-playground account), syncs the working tree, builds and runs the app there, and shows it on the laptop through an SSH tunnel. Triggers on "build on a remote box", "crabbox", "offload the build", "run the app remotely", "I need a second build machine", "cargo build is hogging my laptop". Not for a quick `cargo check`, and not for anything that needs a macOS binary.
---

# Build and run Oxy on a Crabbox box

Crabbox leases an EC2 box, rsyncs the local working tree to it, and runs commands there over SSH. The app binds 127.0.0.1 on the box and is reached only through `crabbox tunnel`. The box holds no credentials.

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
3. `aws sso login --profile oxy-playground`, then `export AWS_PROFILE=oxy-playground`. Every crabbox command needs it (direct mode uses your AWS SSO login).
4. `cargo fetch` has been run on the laptop, so the private git dependencies (oxy-hq/airform, airlayer, airway-internal, snowflake-rs) are in `~/.cargo/git/db`. The box cannot fetch them, so `seed-cargo-git.sh` copies them from there.

Settings live in `.crabbox.yaml` (m8g.2xlarge, on-demand, us-west-2, `crates/server/dist` re-included in the sync). Read its comments before changing it.

## One-command path

```bash
export AWS_PROFILE=oxy-playground
scripts/crabbox/up.sh <slug>
```

It runs warmup, `setup-box.sh`, `seed-cargo-git.sh`, `build-app.sh`, `run-app.sh`, prints the seconds each step took, then prints the tunnel and stop commands. If the lease already exists it skips warmup. On a failure it prints the stop command.

## Edit loop

Edit locally, then:

```bash
crabbox run --id <slug> --no-hydrate --shell '. "$HOME/.cargo/env" && cargo build -p oxy-server'
crabbox run --id <slug> --no-hydrate --no-sync --script scripts/crabbox/stop-app.sh
crabbox run --id <slug> --no-hydrate --no-sync --script scripts/crabbox/run-app.sh
```

The first command syncs the tree and rebuilds. If the web app changed, replace it with `crabbox run --id <slug> --no-hydrate --script scripts/crabbox/build-app.sh` (no `--no-sync`, so the edit reaches the box), which rebuilds the web bundle and then the binary.

Every command that syncs costs 20-27 s even when nothing changed. Pass `--no-sync` whenever no local file changed since the last sync.

How long the rebuild takes depends on which crate the edit is in. Measured 2026-11-30 on the 8 vCPU box, with `main` merged in (74 crates). Each edit appended one public function that nothing calls, then ran `cargo build -p oxy-server`; three runs per crate:

| Edited crate | Rebuild | Crates compiled |
| ---- | ---- | ---- |
| `oxy-server` (the binary's own crate) | 7 s | 1 |
| `oxy-api-experiment` | 9 s | 3 |
| `oxy-api-custom-apps` (the largest crate) | 32 s | 3 |
| `oxy` (`crates/core`) | 23 s | 31 |
| `oxy-shared` | 25-38 s | 69 |

Stopping and starting the app again, seed included, took 35 s. An edit that changes a type many crates use was not measured and will take longer than these.

## View and verify

1. Run `crabbox tunnel --id <slug> --local-port 3000 3000` in the background (it stays in the foreground). Wait for the line `http://127.0.0.1:3000`.
2. Open `http://127.0.0.1:3000/dev-login?as=staff` in a browser tool. The tunnel makes requests arrive from 127.0.0.1, so dev sign-in works.
3. Check `http://127.0.0.1:3000/api/ready` returns success.

`run-app.sh` leaves `OXY_DEV_LOGIN_EMAILS` unset on purpose: set-but-empty turns dev sign-in off. No LLM keys are on the box, so chat runs fail.

## Rules

- One slug per agent or worktree. Never share a slug between agents.
- Always run `scripts/crabbox/down.sh <slug>` when done. A forgotten box keeps costing money until its ttl (4h) or idle timeout (60m) ends.
- Never copy credentials, `~/.config/gh`, or `.env` files with real keys to the box. The sync sends tracked files and untracked files that git does not ignore; gitignored files such as `.env` stay on the laptop (checked 2026-11-30 with `crabbox sync-plan`). An untracked secrets file that is not gitignored would be sent, so check `git status` before the first sync.
- `down.sh` also runs `crabbox cleanup`, which covers the whole account but skips running boxes (checked 2026-11-30 with `--dry-run` while another agent's box was up), so it does not stop another agent's live box.
- The box is disposable. Everything on it is lost on stop.
- Let each `crabbox run` finish. If the local crabbox process is killed mid-command, the next command on that lease waits about 3 minutes ("waiting for reusable workspace owner") before it runs.

## Timings

Measured 2026-11-29. The 8 vCPU column is a full `up.sh` run with the committed config.

| Step | 8 vCPU (m8g.2xlarge) | 16 vCPU (m8g.4xlarge) |
| ---- | ---- | ---- |
| Warmup (lease) | 28 s | 30 s |
| First sync (11,201 files, 276 MiB) | 31 s | 29 s |
| Toolchain install (`setup-box.sh`) | 1m55s | 2m40s |
| Copy private git dependencies (`seed-cargo-git.sh`) | 62 s | not measured |
| Web build | 19 s | 20 s |
| Cold `cargo build -p oxy-server` | 10m41s | about 9 min |
| App start and seed | 17 s | 17 s |
| Whole `up.sh` after warmup | 15m22s | not measured |
| Rebuild after a one-line edit | 7-38 s by crate (table under "Edit loop") + 20-27 s sync | 6 s compile + 20-27 s sync |

## Known limits

- A cold start takes about 16 minutes because nothing is cached yet. More cores do not fix this: going from 8 to 16 vCPU took the cold build from 10m41s to about 9 minutes. A prepared image or a build cache is what will shorten it.
- The box has 8 vCPU on purpose. The on-demand vCPU quota in oxy-playground (L-1216C47A) is 64 since 2026-11-29, which is room for about seven 8 vCPU boxes at once. A 16 vCPU box (`serverType: m8g.4xlarge` in `.crabbox.yaml`) fits, but it only shortens the cold build by about a minute and a half and halves how many boxes can run.
- Direct mode: there is no shared spend cap and no automatic cleanup beyond the lease's own expiry. `down.sh` is the only reliable cleanup.
- Spot boxes were reclaimed after 25 minutes in testing, so the config uses on-demand.
