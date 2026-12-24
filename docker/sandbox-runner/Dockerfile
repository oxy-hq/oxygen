# The guest image of the isolated agent task (`internal-docs/isolation-port.md`,
# "The model proxy"): bash and the Claude CLI, nothing else a task needs.
#
# No secret is baked in. The CLI reaches a model only through the platform's
# model proxy (ANTHROPIC_BASE_URL, set per exec) with a run token it reads on
# stdin; the image holds neither a key nor a token. Scratch is the template's
# memory-backed emptyDir, so the image copies nothing at start.
#
#   docker buildx build --platform linux/arm64 -f docker/sandbox-runner/Dockerfile \
#     -t <ecr>/oxy-sandbox-runner:claude-2.1.351 docker/sandbox-runner
#
# Pinned: the base by digest, the CLI by version and by the SHA-512 of the npm
# tarball (the registry's `dist.integrity`, hex). The linux-arm64 package is
# one native binary (~340 MB), smaller than node + npm + the JS bundle, and it
# needs no Node at run time. Bump all three together.
ARG BASE=debian:trixie-slim@sha256:faa19aad47c2bab02ff384beff2e98af8a452d6a089015a639b502e123d48979

FROM ${BASE} AS fetch
ARG CLAUDE_VERSION=2.1.351
ARG CLAUDE_SHA512=13424b1205cfc5ea9522e9304fb3f346779c603004adf43e3bc49c3518c963615f1f88fa6f6fdbf8e693defacf6ac20be88a17e2258f6fbf5d7bc390b5931a81
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates curl \
 && rm -rf /var/lib/apt/lists/*
RUN curl -fsSL -o /claude.tgz \
      "https://registry.npmjs.org/@anthropic-ai/claude-code-linux-arm64/-/claude-code-linux-arm64-${CLAUDE_VERSION}.tgz" \
 && echo "${CLAUDE_SHA512}  /claude.tgz" | sha512sum -c - \
 && mkdir /out && tar -xzf /claude.tgz -C /out --strip-components=1 package/claude

FROM ${BASE}
# bash is in the base; the CLI is the only addition. No package manager cache,
# no compilers, no Python.
COPY --from=fetch --chmod=0755 /out/claude /usr/local/bin/claude
RUN useradd --uid 10001 --no-create-home --home-dir /nonexistent --shell /usr/sbin/nologin runner
USER 10001:10001
WORKDIR /tmp
# `claude -p` needs no TTY and no config; the wrapper sets HOME to scratch.
ENV DISABLE_TELEMETRY=1 DISABLE_AUTOUPDATER=1
CMD ["sleep", "infinity"]
