# The review proof image

The image the review's proof-run pods start from. A proof run
([design](../../../internal-docs/2026-12-15-review-proof-runs-design.md)) copies a PR's head into
a pod and runs one scoped test; that is only fast if the pod already holds a built tree of `main`
and its node dependencies, because the pod has no network and a cold `cargo` build of a crate
takes minutes. This image is that tree.

## What is in it

- The ARC runner image (`RUNNER_IMAGE`, no default), so the toolchain is the one CI uses: Rust at
  the `rust-toolchain.toml` channel, nextest, Node 26, rsync, `timeout`. User `runner`, uid 1001.
- mold as `/usr/bin/ld`, re-linked as CI's `setup-mold` step does (the runner image ships mold but
  leaves GNU ld in place). GNU ld cannot link `oxy-server`'s arm64 test binary: it is past the reach
  of a direct call (`R_AARCH64_CALL26`).
- `/work-seed`: a tree of `main` built at `/work/src`, with `target/` holding the **unit-test
  binaries** (`cargo nextest run --no-run --lib -p <crate>`) of `PROOF_WARM_CRATES` (default
  `oxy-server oxy-authz oxy-access oxy-custom-apps-host oxy-config-loader agentic-runtime`; one that
  is not in the workspace is skipped with a notice), and `node_modules` for the root pnpm
  workspace (`web-app`, `sdk/*`) and for `scripts/review`.
- The cargo registry and git checkouts, and pnpm with its store (`~/.local`), so nothing is
  fetched at run time. `CARGO_NET_OFFLINE=true`.
- `/work/src` (empty) and `/work/incoming` (empty), both writable by uid 1001; `/work/.seed-sha`,
  the commit `/work-seed` was built from.

`CARGO_PROFILE_DEV_DEBUG=0` is set with `ENV`, so a pod runs with the profile the cache was built
with. Any other change to a variable cargo reads (`RUSTFLAGS`, another profile) misses the whole
cache.

## What is not in it

No secret. The private `oxy-hq` git dependencies are fetched by one `RUN` that reads a GitHub App
token from a BuildKit secret mount (`id=gh_token`); the mount is not part of any layer, and every
later step is offline. Check with `docker history --no-trunc <image>`: no token, and no `.git`
(the build context is a `git archive`).

No model key, no GitHub token, no AWS credentials, no `target/` for a crate outside the list (a
proof for one builds it cold, which the 10-minute limit usually turns into `inconclusive`).

## How it is built

`.github/workflows/review-proof-image.yaml`: weekdays 00:30 UTC and on dispatch, on `main` only,
with the push role `REVIEW_PROOF_IMAGE_ROLE_ARN`. Pushes `<repo>:main` and `<repo>:<sha>`. With
`REVIEW_PROOF_IMAGE_ROLE_ARN`, `REVIEW_PROOF_ECR_REPO` or `REVIEW_PROOF_BASE_IMAGE` unset it does
nothing but print a notice.

Locally (needs the App token in `$GH_TOKEN`, and is slow):

```bash
ctx="$(mktemp -d)"; git archive HEAD | tar -x -C "$ctx"; rm -f "$ctx/.dockerignore"
docker buildx build --platform linux/arm64 -f scripts/review/proof-image/Dockerfile \
  --build-arg RUNNER_IMAGE=<the ARC runner image> --build-arg SEED_SHA="$(git rev-parse HEAD)" \
  --secret id=gh_token,env=GH_TOKEN -t review-proof:local "$ctx"
```

## How the pool uses it

The Agent Sandbox `SandboxTemplate` `review-proof` (infrastructure repo,
`terraform-arc/review-proof.tf`) names `review-proof:main`, and a `SandboxWarmPool` keeps a few
pods ready. The pod's root filesystem is read-only, so `/work/src` and `/work/incoming` are
`emptyDir` volumes, and an `emptyDir` hides what the image has at that path. **The tree is
therefore at `/work-seed`, and the template must restore it before the pod is ready**:
it tars the entries of `/work-seed` into `/work/src` under `bash -o pipefail` (tar keeps the
mtimes, which cargo's fingerprints compare). Not `cp -a /work-seed/.`: that also copies the
directory's own times onto the emptyDir's root, which the pod may not touch, and the init
container fails (the kind demo below found it). A pod
whose `/work/src` is empty makes every proof build cold.

When a proof is claimed, `scripts/review/src/proof-sandbox.ts` untars `git archive <head>` into
`/work/incoming`, syncs it over `/work/src` by checksum (so unchanged files keep their mtimes and
cargo reuses `target/`), writes the one test file, and runs the check.

## Size, and what drives it

Expect tens of GB, of which:

1. `target/` of the warmed crates: the dominant part. `oxy-server`'s unit-test binary alone links
   DuckDB, DataFusion, Arrow and the AWS SDK, and each warmed crate adds its dependency graph's
   rlibs (shared, so the second and later crates add less). Debug info is off.
2. `node_modules` of the pnpm workspace (`web-app` is the bulk) and its store.
3. The ARC runner image underneath (Chromium, Node, the Rust toolchain).
4. The source tree and the cargo registry and git checkouts.

Each crate added to `PROOF_WARM_CRATES` makes pod start (image pull on a new node) slower, so add
one only when the weekly report shows findings landing there. The size is checked by the build's
`du -sh target` line and `docker image ls`.

## Demo on kind

`kind-demo.sh` runs one real proof end to end on a throwaway kind cluster, on any Linux box with
Docker, curl, git, node 26 and pnpm (a Crabbox box does):

```bash
scripts/review/proof-image/kind-demo.sh          # up, fixture, run
scripts/review/proof-image/kind-demo.sh negative # --head at the base: the outcome must be not_reproduced
scripts/review/proof-image/kind-demo.sh down     # delete the cluster
```

On a fresh Crabbox box the user is not yet in the `docker` group's session; prefix the first run
with `KIND_DEMO_OPEN_DOCKER=1`, which opens the Docker socket to every user. Never set it on a
machine anyone keeps.

It downloads pinned, checksummed `kind` and `kubectl`, creates the cluster, applies the Agent
Sandbox v1.0.14 release manifest (`sandbox-with-extensions.yaml`, checksummed), builds
`Dockerfile.demo` (node, pnpm, vitest, `/work-seed`, `/work/.seed-sha`; no Rust) and loads it into
the cluster, then applies the `review-proof` namespace, `SandboxTemplate` and a warm pool of one,
copied from `terraform-arc/review-proof.tf` without what needs Nitro or the ci-box nodes. It
builds a fixture repo (a copy of `scripts/review` with a base commit and a head commit that
breaks `**/` in `globs.ts`) and runs `eval/proof-smoke.ts` on it: the claim, the pod, staging, the
test failing at the head with the predicted text and passing at the base, the outcome, the claim
deleted, and the comment `promote` mode would post.

The model's part is scripted (the test is a file) and there is no Nitro isolation: the pods run on
runc and have a network. `proof-smoke.ts` is also the phase 0 smoke test for the real pool: with
the kubeconfig pointing at oxy-ci it runs one proof through the same code the review uses.

pnpm is the version the root `package.json` pins in `packageManager`: `kind-demo.sh` and
`review-proof-image.yaml` read it and pass it as `--build-arg PNPM_VERSION` (the Dockerfiles'
defaults are the same pin).

**In CI**, `.github/workflows/review-proof-e2e.yaml` runs `kind-demo.sh all`, then `negative`, then
`down` (always) on every pull request that touches what the demo reads (`scripts/review/src/`,
`eval/proof-smoke.ts`, this directory, the reviewer's `package.json` and lockfile, the root
`package.json`'s pnpm pin) or the workflow, and on dispatch. The runner is
a throwaway WarpBuild arm64 VM, so the demo may open the Docker socket there
(`KIND_DEMO_OPEN_DOCKER=1`, which it does only when the runner's user cannot reach Docker).

## Smoke test against the real pool

`.github/workflows/review-proof-smoke.yaml` (dispatch only) is phase 0's "run one proof on oxy-ci"
as a button. It runs on the runner the review uses (`REVIEW_RUNNER`, with the same pinned kubectl),
ignores `REVIEW_PROOF` (it is the check that comes before setting it to `observe`), and stops with
a message when the `review-proof` warm pool cannot be read or claimed from. Input `check`: `vitest`, `rust_unit` or `both`.

`smoke-fixture.sh` builds the scratch clone it proves against: HEAD, one commit adding two tiny
correct modules (`web-app/src/libs/proof-smoke/clamp.ts`, and `crates/kernel/authz/src/proof_smoke.rs`
with one appended `#[cfg(test)] mod proof_smoke;` line in that crate's `lib.rs`), and one commit
breaking both. It adds new files only, so it does not rot as `main` moves, and it prints the base,
head, test paths and predicted failures for the workflow. For each selected check the workflow runs
`proof-smoke.ts` with the head and `--expect reproduced`, then with the head set to the base and
`--expect not_reproduced`, and writes the outcome and pod time of each to the job summary. The
`rust_unit` pod time is the cargo-cache measurement phase 0 wants: with the seed restored a test of
`oxy-authz` takes seconds, and a cold build of the crate takes minutes.
