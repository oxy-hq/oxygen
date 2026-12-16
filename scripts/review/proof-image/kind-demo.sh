#!/usr/bin/env bash
# A review proof run, end to end, on a throwaway kind cluster. Not production: it shows the path
# of one proof (claim, pod, staging, head and merge-base runs, verdict, claim deleted, the comment
# promote mode posts) through the real code, against a real Agent Sandbox warm pool.
#
#   scripts/review/proof-image/kind-demo.sh [all|up|fixture|run|negative|down]
#
#   up        kind + kubectl (pinned, checksummed), the cluster, Agent Sandbox v1.0.14, the demo
#             image, the `review-proof` namespace, template and a warm pool of one
#   fixture   the demo repo: a copy of scripts/review with a base commit and a head commit that
#             injects a bug into globs.ts
#   run       eval/proof-smoke.ts on the fixture: expects `reproduced`
#   negative  the same with --head set to the base, where the test passes: must fail the smoke
#   all       up, fixture, run (the default)
#   down      deletes the kind cluster
#
# Needs a Linux box with Docker, curl, git, node 26 and pnpm. Idempotent: every step checks first.
# Not in scope, and different from production: the model writing the test (the test is a file here)
# and Nitro isolation (the pool pods run on runc, with no runtimeClassName and no network-isolated
# annotation, so they do have a network).
set -euo pipefail

KIND_VERSION=v0.33.0
KUBECTL_VERSION=v1.37.4
AGENT_SANDBOX_VERSION=v1.0.14
AGENT_SANDBOX_URL="https://github.com/kubernetes-sigs/agent-sandbox/releases/download/${AGENT_SANDBOX_VERSION}/sandbox-with-extensions.yaml"
AGENT_SANDBOX_SHA256=7cabe92916d420097f3f540f4b7e8b5bd93fcd38ed9a159e00e8b8a5f9489a40

CLUSTER=review-proof-demo
NAMESPACE=review-proof
IMAGE=review-proof-demo:local
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$HERE/../../.." && pwd)"
DEMO_DIR="${DEMO_DIR:-$HOME/.cache/review-proof-demo}"
BIN="$DEMO_DIR/bin"
FIXTURE="$DEMO_DIR/fixture"
export PATH="$BIN:$PATH"

say() { printf '\n### %s\n' "$*"; }

case "$(uname -m)" in
  x86_64 | amd64) ARCH=amd64 ;;
  aarch64 | arm64) ARCH=arm64 ;;
  *) echo "unsupported architecture $(uname -m)" >&2; exit 1 ;;
esac
declare -A KIND_SHA=(
  [amd64]=aee6151561422756b764a4ae28e7f44cda5af5a9eead3cc9985112b1de8d8e0d
  [arm64]=20022bee6cfcd5086cb7234d218e3454e6090022f2a8f55d1fa7fcf42c3867a2
)
declare -A KUBECTL_SHA=(
  [amd64]=dbb78632a3ce9f64c5dbe98bf4200d3063ef67f806745cdf95caf0e1497f4ca8
  [arm64]=266da77a984d697e61062c7e37ddfee81b95804913ea7e564a9188a04784d871
)

# Download $1 to $2 and keep it only if its sha256 is $3.
fetch() {
  local url=$1 dest=$2 want=$3 tmp
  tmp="$(mktemp)"
  curl -fsSL --retry 3 "$url" -o "$tmp"
  if [ "$(sha256sum "$tmp" | cut -d' ' -f1)" != "$want" ]; then
    rm -f "$tmp"; echo "checksum mismatch for $url" >&2; exit 1
  fi
  install -m 0755 "$tmp" "$dest"; rm -f "$tmp"
}

ensure_docker() {
  if docker info >/dev/null 2>&1; then return; fi
  # A fresh login is needed for a new docker group membership. On a throwaway box (a Crabbox box
  # right after setup), KIND_DEMO_OPEN_DOCKER=1 opens the socket to every user instead; never on a
  # machine anyone keeps.
  if [ "${KIND_DEMO_OPEN_DOCKER:-}" != 1 ]; then
    echo "docker is not usable as $USER: log in again after joining the docker group, or on a throwaway box set KIND_DEMO_OPEN_DOCKER=1" >&2
    exit 1
  fi
  echo "opening /var/run/docker.sock to every user (KIND_DEMO_OPEN_DOCKER=1)"
  sudo -n chmod 666 /var/run/docker.sock
  docker info >/dev/null
}

ensure_tools() {
  mkdir -p "$BIN"
  if ! "$BIN/kind" version 2>/dev/null | grep -q "${KIND_VERSION#v}"; then
    fetch "https://github.com/kubernetes-sigs/kind/releases/download/${KIND_VERSION}/kind-linux-${ARCH}" \
      "$BIN/kind" "${KIND_SHA[$ARCH]}"
  fi
  if ! "$BIN/kubectl" version --client 2>/dev/null | grep -q "$KUBECTL_VERSION"; then
    fetch "https://dl.k8s.io/release/${KUBECTL_VERSION}/bin/linux/${ARCH}/kubectl" \
      "$BIN/kubectl" "${KUBECTL_SHA[$ARCH]}"
  fi
  kind version
  kubectl version --client | head -1
}

ensure_cluster() {
  if kind get clusters 2>/dev/null | grep -qx "$CLUSTER"; then
    echo "cluster $CLUSTER exists"
  else
    kind create cluster --name "$CLUSTER" --wait 180s
  fi
  kubectl config use-context "kind-$CLUSTER"
  kubectl get nodes -o wide
}

ensure_controller() {
  local manifest="$DEMO_DIR/agent-sandbox-$AGENT_SANDBOX_VERSION.yaml"
  if [ ! -f "$manifest" ] || [ "$(sha256sum "$manifest" | cut -d' ' -f1)" != "$AGENT_SANDBOX_SHA256" ]; then
    fetch "$AGENT_SANDBOX_URL" "$manifest" "$AGENT_SANDBOX_SHA256"
  fi
  # Server-side, as the infrastructure repo applies it: the CRDs are too big for client-side apply.
  kubectl apply --server-side --force-conflicts -f "$manifest" >/dev/null
  kubectl wait --for=condition=Established --timeout=120s \
    crd/sandboxclaims.extensions.agents.x-k8s.io crd/sandboxwarmpools.extensions.agents.x-k8s.io \
    crd/sandboxtemplates.extensions.agents.x-k8s.io crd/sandboxes.agents.x-k8s.io
  kubectl -n agent-sandbox-system rollout status deploy/agent-sandbox-controller --timeout=180s
}

build_image() {
  local ctx
  ctx="$(mktemp -d)"
  cp "$REPO_ROOT/scripts/review/"{package.json,pnpm-lock.yaml,pnpm-workspace.yaml} "$ctx/"
  # pnpm is the version the repo pins in the root package.json (the ARG default is the same pin).
  local pnpm
  pnpm="$(sed -nE 's/.*"packageManager": *"pnpm@([0-9.]+)[+"].*/\1/p' "$REPO_ROOT/package.json")"
  [ -n "$pnpm" ] || { echo "no pnpm@ packageManager in package.json" >&2; exit 1; }
  docker build -q --build-arg "PNPM_VERSION=$pnpm" -f "$HERE/Dockerfile.demo" -t "$IMAGE" "$ctx"
  rm -rf "$ctx"
  kind load docker-image "$IMAGE" --name "$CLUSTER"
}

# The seed init container is review-proof.tf's: it tars the entries inside /work-seed, not `.`.
# This demo found why: with fsGroup the emptyDir's root is owned by root, so `cp -a /work-seed/.`
# fails setting its times ("preserving times for '/work/src/.': Operation not permitted") and the
# pod sticks in Init:Error; tar of `.` fails the same way. pipefail makes a failed read fail the
# step too, instead of leaving a half-seeded pod that still looks ready.
#
# The SandboxTemplate and SandboxWarmPool of terraform-arc/review-proof.tf in the infrastructure
# repo, minus what needs Nitro or the ci-box nodes (runtimeClassName, the network-isolated
# annotation, nodeSelector, tolerations, ephemeral-storage requests), with the demo image, cpu 1,
# memory 2Gi and a pool of one. The namespace is `restricted`, as there.
apply_pool() {
  # A pool keeps the pods it made from the template as it was, so a re-run starts it afresh.
  kubectl -n "$NAMESPACE" delete sandboxwarmpool review-proof --ignore-not-found --wait=true 2>/dev/null || true
  kubectl apply -f - <<YAML
apiVersion: v1
kind: Namespace
metadata:
  name: $NAMESPACE
  labels:
    pod-security.kubernetes.io/enforce: restricted
---
apiVersion: extensions.agents.x-k8s.io/v1beta1
kind: SandboxTemplate
metadata:
  name: review-proof
  namespace: $NAMESPACE
spec:
  networkPolicyManagement: Unmanaged
  podTemplate:
    metadata:
      labels:
        oxy-ci/box: review-proof
    spec:
      automountServiceAccountToken: false
      enableServiceLinks: false
      securityContext:
        runAsNonRoot: true
        runAsUser: 1001
        runAsGroup: 1001
        fsGroup: 1001
        fsGroupChangePolicy: OnRootMismatch
        seccompProfile:
          type: RuntimeDefault
      initContainers:
        - name: seed
          image: $IMAGE
          imagePullPolicy: Never
          command: ["bash", "-o", "pipefail", "-c", "cd /work-seed && tar -cf - \$(ls -A) | tar -C /work/src -xf -"]
          securityContext: &sec
            allowPrivilegeEscalation: false
            readOnlyRootFilesystem: true
            capabilities:
              drop: ["ALL"]
          resources:
            requests: {cpu: "1", memory: 1Gi}
            limits: {cpu: "1", memory: 1Gi}
          volumeMounts:
            - {name: src, mountPath: /work/src}
      containers:
        - name: proof
          image: $IMAGE
          imagePullPolicy: Never
          command: ["sleep", "infinity"]
          securityContext: *sec
          resources:
            requests: {cpu: "1", memory: 2Gi}
            limits: {cpu: "1", memory: 2Gi}
          readinessProbe:
            exec:
              command: ["test", "-s", "/work/.seed-sha"]
            periodSeconds: 5
          volumeMounts:
            - {name: src, mountPath: /work/src}
            - {name: incoming, mountPath: /work/incoming}
            - {name: tmp, mountPath: /tmp}
      volumes:
        - {name: src, emptyDir: {sizeLimit: 4Gi}}
        - {name: incoming, emptyDir: {sizeLimit: 2Gi}}
        - {name: tmp, emptyDir: {sizeLimit: 2Gi}}
---
apiVersion: extensions.agents.x-k8s.io/v1beta1
kind: SandboxWarmPool
metadata:
  name: review-proof
  namespace: $NAMESPACE
spec:
  replicas: 1
  sandboxTemplateRef:
    name: review-proof
YAML
  echo "waiting for the warm pool's pod"
  local ready='{range .items[*]}{.status.conditions[?(@.type=="Ready")].status}{"\n"}{end}'
  for _ in $(seq 1 120); do
    kubectl -n "$NAMESPACE" get pods -o jsonpath="$ready" 2>/dev/null | grep -q True && break
    sleep 5
  done
  kubectl -n "$NAMESPACE" get pods -o jsonpath="$ready" | grep -q True
  kubectl -n "$NAMESPACE" get sandboxtemplates,sandboxwarmpools,pods -o wide
}

cmd_up() {
  say "tools"; ensure_docker; ensure_tools
  say "cluster"; ensure_cluster
  say "Agent Sandbox $AGENT_SANDBOX_VERSION"; ensure_controller
  say "demo image"; build_image
  say "namespace, template and warm pool"; apply_pool
}

# The test the model would have written, as a file: it passes at the base and fails at the head.
write_test() {
  cat >| "$DEMO_DIR/globs.test.ts" <<'TS'
import { expect, test } from "vitest";
import { globToRegExp } from "./globs.ts";

test("a ** segment spans nested directories", () => {
  const re = globToRegExp("src/**/a.ts");
  expect(
    re.test("src/x/y/a.ts"),
    "globToRegExp: src/**/a.ts must match a file in nested directories"
  ).toBe(true);
});
TS
}

# git without the box's own configuration (a global core.fsmonitor, signing, hooks) in the way.
fx() {
  GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_SYSTEM=/dev/null \
    git --no-pager -C "$FIXTURE" -c core.fsmonitor=false -c commit.gpgsign=false -c core.hooksPath=/dev/null "$@"
}

cmd_fixture() {
  say "fixture repo"
  mkdir -p "$DEMO_DIR"; write_test
  rm -rf "$FIXTURE"; mkdir -p "$FIXTURE/scripts"
  rsync -a --exclude node_modules --exclude .git "$REPO_ROOT/scripts/review" "$FIXTURE/scripts/"
  fx init -q -b main
  fx config user.name "Demo"; fx config user.email "demo@example.invalid"
  fx add -A; fx commit -q -m "base: scripts/review as it is"
  # The bug: after the `**/` of a glob the loop skipped one character too few, so the `/` was
  # emitted again and `src/**/a.ts` needed a double slash to match anything nested.
  sed -i 's|i += slash ? 2 : 1;|i += 1;|' "$FIXTURE/scripts/review/src/globs.ts"
  grep -q 'i += 1;' "$FIXTURE/scripts/review/src/globs.ts" || { echo "bug not injected" >&2; exit 1; }
  fx add -A; fx commit -q -m "globs: simplify the ** step"
  fx log --oneline
  echo "bug injected at head:"; fx diff HEAD~1 HEAD | sed 's/^/    /'
}

ensure_host_deps() {
  if [ ! -d "$REPO_ROOT/scripts/review/node_modules" ]; then
    (cd "$REPO_ROOT/scripts/review" && pnpm install --frozen-lockfile)
  fi
}

smoke() { # smoke <base-sha> <head-sha> <expect>; the fixture is checked out at <head-sha>
  local base=$1 head=$2
  (cd "$REPO_ROOT" && node scripts/review/eval/proof-smoke.ts \
    --repo "$FIXTURE" --base "$base" --head "$head" --check vitest \
    --file scripts/review/src/globs.test.ts --test-file "$DEMO_DIR/globs.test.ts" \
    --predicted "must match a file in nested directories" \
    --finding "globToRegExp no longer matches nested paths for a ** segment" \
    --expect "$3" --namespace "$NAMESPACE" --pool review-proof)
}

cmd_run() {
  [ -d "$FIXTURE/.git" ] || cmd_fixture
  ensure_host_deps
  say "proof run: the test must fail at head and pass at base"
  kubectl config current-context
  kubectl -n "$NAMESPACE" get sandboxclaims,pods
  smoke "$(fx rev-parse HEAD~1)" "$(fx rev-parse HEAD)" reproduced
}

# --head at the base: the test passes there, so the outcome must be not_reproduced. Asked for by
# name, not as "any non-zero exit": a crash, a bad flag or a skipped proof (no pod) exits non-zero
# too, and must fail this step, not pass it.
cmd_negative() {
  [ -d "$FIXTURE/.git" ] || cmd_fixture
  ensure_host_deps
  say "negative: head = base, the test passes, so the outcome must be not_reproduced"
  fx checkout -q HEAD~1
  local rc=0 base
  base="$(fx rev-parse HEAD)"
  smoke "$base" "$base" not_reproduced || rc=$?
  fx checkout -q main
  return "$rc"
}

cmd_down() {
  if command -v kind >/dev/null 2>&1 && kind get clusters 2>/dev/null | grep -qx "$CLUSTER"; then
    kind delete cluster --name "$CLUSTER"
  else
    echo "no cluster $CLUSTER"
  fi
}

case "${1:-all}" in
  up) cmd_up ;;
  fixture) cmd_fixture ;;
  run) cmd_run ;;
  negative) cmd_negative ;;
  all) cmd_up; cmd_fixture; cmd_run ;;
  down) cmd_down ;;
  *) echo "usage: $0 [all|up|fixture|run|negative|down]" >&2; exit 2 ;;
esac
