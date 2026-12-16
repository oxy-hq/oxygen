# syntax=docker/dockerfile:1.7
#
# The proof-run pod image: the ARC runner image plus a tree of `main` that is already built.
# A review's `prove` call claims a pod from a warm pool of this image, syncs the PR head over
# /work/src and builds one test on top, so cargo recompiles only what the PR changed. Why it
# exists and how the pool uses it: README.md here and internal-docs/2026-12-15-review-proof-runs-design.md
# ("The build cache is the hard part").
#
# The build context is a `git archive` of main (review-proof-image.yaml makes it), not the
# repository: no .git, no untracked files, and not the root .dockerignore, which drops scripts/,
# sdk/ and tests/ that this image needs.
#
# What a running pod must keep true, because the pool pods have no network and a read-only root
# filesystem apart from /work/src, /work/incoming and /tmp:
#   - every env var that reaches cargo is set here with ENV, not in a RUN, so the pod runs with
#     the profile the cache was built with (a different CARGO_PROFILE_* changes every hash);
#   - nothing is fetched at run time: cargo is offline, pnpm's store is in the image.
#
# NO SECRET IN A LAYER. The one thing that needs a credential is fetching the private oxy-hq git
# dependencies; that RUN reads the token from a BuildKit secret mount, which is never part of the
# image, and the build itself runs offline after it.

# The ARC runner image (infrastructure repo, terraform-arc/runner-image/): Rust at the
# rust-toolchain.toml channel, nextest, Node 26 and 24 in /opt/hostedtoolcache, rsync, jq.
# No default: a proof image built on another base would run tests under a different toolchain
# than CI, which is the one thing "fails here" must not depend on.
ARG RUNNER_IMAGE
FROM ${RUNNER_IMAGE} AS seed

USER root

# The runner user is uid 1001 in the base image, and the pods run as 1001 too (SandboxTemplate).
RUN test "$(id -u runner)" = 1001
# /work/src is where the tree is built and run, /work/incoming is where `git archive <head>` is
# untarred; the shipped stage (last in this file) moves the built tree to /work-seed.
RUN mkdir -p /work/src /work/incoming && chown -R runner:runner /work

# Node on a stable PATH: the tool cache dir is versioned (/opt/hostedtoolcache/node/26.x.y/arm64).
RUN set -eu; node_bin="$(ls -d /opt/hostedtoolcache/node/26.*/*/bin | head -1)"; \
    for b in node npm npx corepack; do ln -sf "$node_bin/$b" "/usr/local/bin/$b"; done; \
    node --version

# mold as the system linker, as CI's setup-mold step makes it: the runner image ships mold in
# /usr/local and leaves /usr/bin/ld as GNU ld for that step to re-link. GNU ld cannot link
# oxy-server's test binary on arm64 (past the +-128 MiB reach of a direct call: "relocation
# truncated to fit: R_AARCH64_CALL26"); mold adds the range thunks. Both stages need it: the seed
# links the warm crates, and a pod links its proof's test binary.
RUN set -eu; mold --version; ln -sf "$(command -v mold)" /usr/bin/ld; ld --version | head -1

USER runner
WORKDIR /work/src

# Same as CI's `just` recipes and the build cache job (rust-build-performance.md). Debug info off:
# the proof run reads a test's output, not a backtrace through the debugger, and it roughly halves
# target/. .cargo/config.toml (copied below) keeps `incremental = true`, which is part of the
# hash, so the pod must not change it either.
#
# CARGO_HOME is inside the tree, at /work/src/.cargo-home, because the pod's root filesystem is
# read-only and cargo writes to CARGO_HOME even offline (the package-cache lock): the copy of the
# seed into the pod's /work/src emptyDir brings the registry and git checkouts along and makes
# them writable. Registry and git dependencies are fingerprinted by package id, not by mtime or
# path, so moving them costs no rebuild. The proof's in-pod sync must leave `.cargo-home` alone
# (it excludes it with `target` and `node_modules`). rustup's proxies and nextest stay in
# /home/runner/.cargo/bin, on PATH below.
ENV CARGO_PROFILE_DEV_DEBUG=0 \
    CARGO_HOME=/work/src/.cargo-home \
    CARGO_NET_GIT_FETCH_WITH_CLI=true \
    CARGO_TERM_COLOR=never \
    PNPM_HOME=/home/runner/.local/share/pnpm \
    PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD=1 \
    CI=true
ENV PATH=/home/runner/.local/bin:/home/runner/.cargo/bin:${PATH}

# pnpm at the version the repo pins (package.json "packageManager"), installed into the image so a
# pod never has to download it. corepack would fetch it lazily at first use, which a pod cannot.
ARG PNPM_VERSION=12.29.0
RUN npm install -g --prefix /home/runner/.local "pnpm@${PNPM_VERSION}" && pnpm --version

# The tree. Copied before the fetch/build so a layer cache that reuses the dependency layers
# works on a build of the same Cargo.lock; the workflow does not rely on it.
COPY --chown=runner:runner . /work/src

# Private git dependencies (airlayer, airform, airway-internal, snowflake-rs). `cargo fetch`
# shells out to git (CARGO_NET_GIT_FETCH_WITH_CLI) which asks the credential helper below for the
# password; the helper reads the secret mount at the moment git asks. The token is never in an env
# var of the image, in a command line, in ~/.cargo/config, or in a URL, and the mount does not
# exist in later RUNs. Everything after this is `--offline`.
RUN --mount=type=secret,id=gh_token,uid=1001,mode=0400 \
    GIT_CONFIG_COUNT=1 \
    GIT_CONFIG_KEY_0=credential.https://github.com.helper \
    GIT_CONFIG_VALUE_0='!f() { test "$1" = get || exit 0; echo username=x-access-token; echo "password=$(cat /run/secrets/gh_token)"; }; f' \
    cargo fetch --locked

# The unit-test binaries the proof runs build, one invocation per crate and exactly the command the
# pod will run (`cargo nextest run -p <crate> --lib`): one invocation over all the crates would
# unify features across them and leave each crate's own feature set unbuilt. A crate that is not in
# the workspace any more is skipped with a notice, so a rename never breaks the image build; the
# next run shows it in the log. `--no-run` builds and links without running.
ARG PROOF_WARM_CRATES="oxy-server oxy-authz oxy-access oxy-custom-apps-host oxy-config-loader agentic-runtime"
RUN set -eu; export CARGO_NET_OFFLINE=true; \
    for c in $PROOF_WARM_CRATES; do \
      if cargo pkgid -p "$c" >/dev/null 2>&1; then \
        echo "::warm $c"; cargo nextest run --no-run --lib -p "$c"; \
      else echo "::notice::PROOF_WARM_CRATES names $c, which is not in the workspace; skipped"; fi; \
    done; \
    du -sh target

# Node dependencies, from the lockfiles, into the image's pnpm store. The repo root is a pnpm
# workspace (web-app, sdk/*); scripts/review is its own root (its pnpm-workspace.yaml is empty).
# The reviewer's own deps are the ones a `scripts/review` test needs; --prod would drop the
# TypeScript the check commands use, so it installs everything.
RUN pnpm install --frozen-lockfile \
    && cd scripts/review && pnpm install --frozen-lockfile

# ---------------------------------------------------------------------------
# The image that ships. A second stage, so the built tree exists in it exactly once: moving
# /work/src to /work-seed inside the stage above would leave the first copy in an earlier layer
# and double the image. Only what the tree needs comes across (the cargo registry and git
# checkouts, pnpm and its store), never the toolchain, which the base layers already hold.
#
# The tree was built at /work/src because cargo's hashes include the workspace path (path
# dependencies are keyed by it), so the pod must run it from /work/src too. But the pod's /work/src
# is an emptyDir (the only place besides /tmp and /work/incoming a read-only-root pod can write),
# which starts empty and hides whatever the image has there. So the image holds the tree at
# /work-seed, and the SandboxTemplate restores it before the pod is ready:
# `tar -cf - $(ls -A) | tar -C /work/src -xf -` from /work-seed, under bash -o pipefail (tar keeps
# the mtimes that cargo's fingerprints compare; `cp -a /work-seed/.` fails on the emptyDir's root,
# which the pod cannot chmod or touch: kind-demo.sh found it). An empty
# /work/src is the signature of a template that skips this step: every proof then builds cold and
# times out. README.md, "How the pool uses it".
# ---------------------------------------------------------------------------
FROM ${RUNNER_IMAGE}
USER root
ARG SEED_SHA=unknown
RUN mkdir -p /work/src /work/incoming && chown runner:runner /work /work/src /work/incoming \
    && echo "$SEED_SHA" > /work/.seed-sha
RUN set -eu; node_bin="$(ls -d /opt/hostedtoolcache/node/26.*/*/bin | head -1)"; \
    for b in node npm npx corepack; do ln -sf "$node_bin/$b" "/usr/local/bin/$b"; done
# mold as the linker, as in the seed stage.
RUN set -eu; mold --version; ln -sf "$(command -v mold)" /usr/bin/ld; ld --version | head -1
# The tree carries its own CARGO_HOME (.cargo-home: the registry and git checkouts), see the seed
# stage's ENV.
COPY --from=seed --chown=runner:runner /work/src /work-seed
COPY --from=seed --chown=runner:runner /home/runner/.local /home/runner/.local
USER runner
WORKDIR /work/src
# pnpm (11 and 12) checks the lockfile before `pnpm exec` and installs when it differs, which a pod with
# no network cannot do: a PR that changes a lockfile then fails its proof as inconclusive instead.
ENV CARGO_PROFILE_DEV_DEBUG=0 \
    CARGO_HOME=/work/src/.cargo-home \
    CARGO_NET_GIT_FETCH_WITH_CLI=true \
    CARGO_NET_OFFLINE=true \
    pnpm_config_verify_deps_before_run=false \
    CARGO_TERM_COLOR=never \
    PNPM_HOME=/home/runner/.local/share/pnpm \
    PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD=1 \
    CI=true
ENV PATH=/home/runner/.local/bin:/home/runner/.cargo/bin:${PATH}
