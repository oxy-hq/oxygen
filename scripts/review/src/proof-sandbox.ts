// Proof runs, the process half: claim a pod from the Agent Sandbox warm pool, copy the PR head
// into it, run one check, and always give the claim back. Everything goes through `kubectl`
// spawned with an argv array: no model-supplied string is ever parsed by a shell. The only
// shell scripts below are fixed strings, and what varies reaches them as positional arguments.
//
// Fail open: any problem before the head run is a `skipped` result, never an exception, so a
// cluster that is down cannot fail a review (design, "Fail open on infrastructure").

import { type ChildProcess, spawn } from "node:child_process";
import {
  commandFor,
  cwdFor,
  type ProofRequest,
  type RunOutput,
  stripAnsi,
  tailOf
} from "./proof.ts";

// Agent Sandbox v1.0.14 serves SandboxClaim at extensions.agents.x-k8s.io/v1beta1 and Sandbox
// at agents.x-k8s.io/v1beta1; neither has an earlier served version. Sources, at the tag:
// https://github.com/kubernetes-sigs/agent-sandbox/blob/v1.0.14/extensions/api/v1beta1/groupversion_info.go
// https://github.com/kubernetes-sigs/agent-sandbox/blob/v1.0.14/extensions/api/v1beta1/sandboxclaim_types.go
// https://github.com/kubernetes-sigs/agent-sandbox/releases/download/v1.0.14/extensions.yaml
export const CLAIM_API = "extensions.agents.x-k8s.io/v1beta1";
export const CLAIM_KIND = "SandboxClaim";
export const CLAIM_RESOURCE = "sandboxclaims.extensions.agents.x-k8s.io";
export const SANDBOX_RESOURCE = "sandboxes.agents.x-k8s.io";
// A Sandbox that adopted a warm-pool pod names it here; otherwise the pod carries the
// Sandbox's own name (controllers/sandbox_controller.go `resolvePodName`, same tag).
export const POD_NAME_ANNOTATION = "agents.x-k8s.io/pod-name";

export interface SandboxJob {
  head: string;
  mergeBase: string;
  cwd: string; // the checkout the review reads
  req: ProofRequest;
  timeoutMs: number;
  claimWaitMs: number;
  runBase: boolean;
  /**
   * When the round must be done with proofs, in epoch ms (round start + `PROOF_DEADLINE_MS`).
   * Absent: no deadline, the timeouts above are all there is.
   */
  deadlineAt?: number;
}

export interface SandboxResult {
  pod: string;
  head: RunOutput;
  headFull: string;
  base?: RunOutput | "absent";
  skipped?: string; // set when infra failed: the tool answers skipped
  /** Why `base` is absent when `runBase` asked for it and the time ran out (the tool says so). */
  baseNote?: string;
}

export interface SandboxRunner {
  run(job: SandboxJob, signal?: AbortSignal): Promise<SandboxResult>;
}

export interface ProcResult {
  code: number | null;
  output: string; // stdout and stderr, in arrival order
  timedOut: boolean;
  missing: boolean; // the program is not on PATH
}

export interface ProcOptions {
  cwd?: string;
  input?: string;
  timeoutMs?: number;
  signal?: AbortSignal;
}

/** The seam tests replace: every process this file starts goes through it. */
export interface Spawner {
  run(argv: readonly string[], opts?: ProcOptions): Promise<ProcResult>;
  /** `from` (run in opts.cwd) stdout into `to` stdin; the result is `to`'s, or `from`'s failure. */
  pipe(from: readonly string[], to: readonly string[], opts?: ProcOptions): Promise<ProcResult>;
}

const MAX_CAPTURE = 8 * 1024 * 1024;
// What a child may see: in-cluster auth needs only these. Nothing else from the review job's
// environment, AWS_* and the model key included.
const ENV_KEEP = /^(PATH|HOME|KUBECONFIG|KUBERNETES_.*)$/;
export const childEnv = (env: NodeJS.ProcessEnv = process.env): NodeJS.ProcessEnv =>
  Object.fromEntries(Object.entries(env).filter(([k]) => ENV_KEEP.test(k)));

/** Output capture that keeps the last `MAX_CAPTURE` bytes. */
class Capture {
  private chunks: Buffer[] = [];
  private size = 0;
  add(b: Buffer): void {
    this.chunks.push(b);
    this.size += b.length;
    while (this.size > MAX_CAPTURE && this.chunks.length > 1)
      this.size -= this.chunks.shift()?.length ?? 0;
  }
  text(): string {
    return Buffer.concat(this.chunks).toString("utf8");
  }
}

interface Handle {
  child: ChildProcess;
  done: Promise<{ code: number | null; missing: boolean }>;
}

function launch(
  argv: readonly string[],
  cap: Capture,
  cwd: string | undefined,
  stdin: boolean
): Handle {
  const [cmd = "", ...args] = argv;
  const child = spawn(cmd, args, {
    cwd,
    env: childEnv(),
    stdio: [stdin ? "pipe" : "ignore", "pipe", "pipe"]
  });
  child.stdout?.on("data", (b: Buffer) => cap.add(b));
  child.stderr?.on("data", (b: Buffer) => cap.add(b));
  child.stdin?.on("error", () => {}); // EPIPE when the child exits first
  const done = new Promise<{ code: number | null; missing: boolean }>((resolve) => {
    child.on("error", (e: NodeJS.ErrnoException) =>
      resolve({ code: null, missing: e.code === "ENOENT" })
    );
    child.on("close", (code) => resolve({ code, missing: false }));
  });
  return { child, done };
}

/** Kill the children when the timer or the signal fires; report whether the timer did. */
function guard(
  children: ChildProcess[],
  opts: ProcOptions
): { fired: () => boolean; stop: () => void } {
  let timedOut = false;
  const kill = () => children.forEach((c) => c.kill("SIGKILL"));
  const timer = opts.timeoutMs
    ? setTimeout(() => {
        timedOut = true;
        kill();
      }, opts.timeoutMs)
    : undefined;
  if (opts.signal?.aborted) kill();
  else opts.signal?.addEventListener("abort", kill, { once: true });
  return {
    fired: () => timedOut,
    stop: () => {
      if (timer) clearTimeout(timer);
      opts.signal?.removeEventListener("abort", kill);
    }
  };
}

/** Wire the consumer's stdin: from the producer's stdout, or from the input, or closed. */
function feed(consumer: Handle, producer: Handle | undefined, input: string | undefined): void {
  const stdin = consumer.child.stdin;
  if (!stdin) return;
  if (producer) producer.child.stdout?.pipe(stdin);
  else if (input === undefined) stdin.end();
  else stdin.end(input);
}

const NO_PRODUCER = { code: 0, missing: false };

async function runProcs(
  argvs: readonly (readonly string[])[],
  opts: ProcOptions
): Promise<ProcResult> {
  const cap = new Capture();
  const [first, second] = argvs;
  const consumer = launch(second ?? first ?? [], cap, second ? undefined : opts.cwd, true);
  const producer = second ? launch(first ?? [], cap, opts.cwd, false) : undefined;
  const g = guard(producer ? [producer.child, consumer.child] : [consumer.child], opts);
  feed(consumer, producer, opts.input);
  const [prod, cons] = await Promise.all([producer?.done ?? NO_PRODUCER, consumer.done]);
  g.stop();
  const code = prod.code !== 0 ? prod.code : cons.code;
  return { code, output: cap.text(), timedOut: g.fired(), missing: prod.missing || cons.missing };
}

export const nodeSpawner: Spawner = {
  run: (argv, opts = {}) => runProcs([argv], opts),
  pipe: (from, to, opts = {}) => runProcs([from, to], opts)
};

// Fixed in-pod scripts. Each takes its variable parts as "$1", "$2": never interpolated.
const CLEAR_INCOMING = "find /work/incoming -mindepth 1 -delete";
// Bring /work/src to the incoming tree by content, not mtime, so a file that did not change
// keeps the seed's mtime and cargo reuses the warm target/. rsync when the image has it.
const SYNC_TREE = [
  "set -eu",
  "if command -v rsync >/dev/null 2>&1; then",
  "  exec rsync -rc --delete --exclude target --exclude node_modules --exclude .cargo-home /work/incoming/ /work/src/",
  "fi",
  "cd /work/incoming",
  "find . -type f | while IFS= read -r f; do",
  '  if ! cmp -s "$f" "/work/src/$f"; then mkdir -p "$(dirname "/work/src/$f")"; cp "$f" "/work/src/$f"; fi',
  "done",
  "cd /work/src",
  "find . \\( -path ./target -o -name node_modules -o -path ./.cargo-home -o -path ./.git \\) -prune -o -type f -print |",
  '  while IFS= read -r f; do [ -e "/work/incoming/$f" ] || rm -f "$f"; done'
].join("\n");
const IN_DIR = 'cd "$1" || exit 97; shift; exec "$@"';

const REVISION = /^[A-Za-z0-9][A-Za-z0-9._/-]{0,99}$/;
const NO_ACCESS =
  /refused|unauthorized|forbidden|no configuration|unable to connect|Unable to connect|couldn't get current server|doesn't have a resource type|could not find the requested resource/i;
const GRACE_MS = 30_000;
// The round's clock (`SandboxJob.deadlineAt`). A proof that would start with less than
// MIN_START_MS left is skipped; each run's timeout leaves STAGING_MARGIN_MS for copying the
// tree in and for the claim to be given back; a run needs MIN_RUN_MS of test time to be worth
// starting. The claim's own expiry is the proof's whole allowance plus CLAIM_SLACK_MS, and never
// later than the deadline plus DEADLINE_SLACK_MS.
export const MIN_START_MS = 4 * 60_000;
export const STAGING_MARGIN_MS = 2 * 60_000;
export const MIN_RUN_MS = 60_000;
export const CLAIM_SLACK_MS = 3 * 60_000;
export const DEADLINE_SLACK_MS = 5 * 60_000;
export const NO_TIME = "no time left in the round";
// Bound on the signal-time cleanup: a cancelled job must exit, not wait on a slow API server.
const RELEASE_TIMEOUT_MS = 5_000;
const OUTPUT_ENV = ["NO_COLOR=1", "CARGO_TERM_COLOR=never", "FORCE_COLOR=0", "CI=1"];

const EMPTY: RunOutput = { exit: null, timedOut: false, tail: "" };
const skip = (reason: string, pod = ""): SandboxResult => ({
  pod,
  head: EMPTY,
  headFull: "",
  skipped: reason
});
const firstLine = (s: string): string => stripAnsi(s).trim().split("\n")[0]?.slice(0, 200) ?? "";

class Skipped extends Error {}

/** What the helpers below need to reach the cluster: the spawner and the kubectl prefix. */
interface Kube {
  sp: Spawner;
  kube: (...args: string[]) => string[];
}

/** Claims created and not yet deleted: what a cancelled review must still give back. */
class ClaimRegistry {
  private readonly live = new Set<string>();

  add(name: string): void {
    this.live.add(name);
  }

  /** Delete every outstanding claim in one bounded call. */
  async releaseAll(k: Kube): Promise<void> {
    const names = [...this.live];
    if (!names.length) return;
    await k.sp
      .run(k.kube("delete", CLAIM_RESOURCE, ...names, "--wait=false", "--ignore-not-found"), {
        timeoutMs: RELEASE_TIMEOUT_MS
      })
      .catch(() => {});
    for (const n of names) this.live.delete(n);
  }

  /** Always runs: the claim is released on success, timeout, error and abort alike. */
  async delete(k: Kube, claim: string): Promise<void> {
    this.live.delete(claim);
    await k.sp
      .run(k.kube("delete", CLAIM_RESOURCE, claim, "--wait=false", "--ignore-not-found"), {
        timeoutMs: 30_000
      })
      .catch(() => {});
  }
}

/** Time left in the round, or null when the job has no deadline. */
const timeLeft = (job: SandboxJob, now: () => number): number | null =>
  job.deadlineAt === undefined ? null : job.deadlineAt - now();

function checkTimeLeft(job: SandboxJob, now: () => number): void {
  const left = timeLeft(job, now);
  if (left !== null && left < MIN_START_MS) throw new Skipped(NO_TIME);
}

/** The timeout for the next run: the job's own, cut to what the round has left; null if none. */
function runTimeout(job: SandboxJob, now: () => number): number | null {
  const left = timeLeft(job, now);
  if (left === null) return job.timeoutMs;
  const room = left - STAGING_MARGIN_MS;
  return room < MIN_RUN_MS ? null : Math.min(job.timeoutMs, room);
}

/** When the claim expires on its own: the proof's whole allowance, capped by the round. */
function shutdownTime(job: SandboxJob, now: () => number): string {
  const runs = job.runBase ? 2 : 1;
  const allowance = job.claimWaitMs + runs * (job.timeoutMs + STAGING_MARGIN_MS) + CLAIM_SLACK_MS;
  const cap = job.deadlineAt === undefined ? Infinity : job.deadlineAt + DEADLINE_SLACK_MS;
  return new Date(Math.min(now() + allowance, cap)).toISOString();
}

async function existedAtBase(sp: Spawner, job: SandboxJob): Promise<boolean> {
  const { path } = job.req.test;
  // A vitest proof adds a new file, so the code under test is the sibling it is named for.
  const targets =
    job.req.check.kind === "rust_unit"
      ? [path]
      : [".ts", ".tsx"].map((x) => path.replace(/\.test\.tsx?$/, x));
  for (const t of targets) {
    const r = await sp.run(["git", "cat-file", "-e", `${job.mergeBase}:${t}`], { cwd: job.cwd });
    if (r.code === 0) return true;
  }
  return false;
}

async function must(k: Kube, argv: string[], what: string, opts: ProcOptions): Promise<void> {
  const r = await k.sp.run(argv, opts);
  if (r.code !== 0) throw new Skipped(`${what} failed: ${firstLine(r.output)}`);
}

/**
 * The template's container (review-proof.tf). Named on every exec, or kubectl picks a default and
 * says so on stderr ("Defaulted container ..."), which then lands in the output the judge reads.
 */
const PROOF_CONTAINER = ["-c", "proof"] as const;

/** Put `rev`'s tree in /work/src (warm cache kept) and the test file on top of it. */
async function stageTree(
  k: Kube,
  pod: string,
  rev: string,
  job: SandboxJob,
  signal?: AbortSignal
): Promise<void> {
  const opts = { timeoutMs: 120_000, ...(signal ? { signal } : {}) };
  const inPod = (...cmd: string[]) => k.kube("exec", ...PROOF_CONTAINER, pod, "--", ...cmd);
  await must(k, inPod("sh", "-c", CLEAR_INCOMING), "clearing the staging dir", opts);
  const tar = await k.sp.pipe(
    ["git", "archive", "--format=tar", rev],
    k.kube("exec", "-i", ...PROOF_CONTAINER, pod, "--", "tar", "-x", "-C", "/work/incoming"),
    { ...opts, cwd: job.cwd }
  );
  if (tar.code !== 0) throw new Skipped(`copying the tree failed: ${firstLine(tar.output)}`);
  await must(k, inPod("sh", "-c", SYNC_TREE, "sh"), "syncing the tree", opts);
  const { test } = job.req;
  const tee = test.apply === "append" ? ["tee", "-a"] : ["tee"];
  const body = test.apply === "append" ? `\n${test.content.replace(/\n?$/, "\n")}` : test.content;
  await must(
    k,
    k.kube("exec", "-i", ...PROOF_CONTAINER, pod, "--", ...tee, `/work/src/${test.path}`),
    "writing the test",
    { ...opts, input: body }
  );
}

/** The check itself, under `timeout` in the pod and a longer one here. */
async function execCheck(
  k: Kube,
  pod: string,
  job: SandboxJob,
  signal?: AbortSignal
): Promise<{ out: RunOutput; full: string }> {
  const secs = Math.max(1, Math.ceil(job.timeoutMs / 1000));
  const dir = `/work/src/${cwdFor(job.req.check)}`.replace(/\/\.$/, "");
  const argv = k.kube(
    "exec",
    ...PROOF_CONTAINER,
    pod,
    "--",
    ...["sh", "-c", IN_DIR, "sh", dir, "env", ...OUTPUT_ENV],
    ...["timeout", "-k", "10", String(secs), ...commandFor(job.req.check)]
  );
  const r = await k.sp.run(argv, {
    timeoutMs: job.timeoutMs + GRACE_MS,
    ...(signal ? { signal } : {})
  });
  const timedOut = r.timedOut || r.code === 124;
  return {
    out: { exit: timedOut ? null : r.code, timedOut, tail: tailOf(r.output) },
    full: r.output
  };
}

export class KubectlSandbox implements SandboxRunner {
  private readonly pool: string;
  private readonly env: Kube;
  private readonly now: () => number;
  private readonly claims = new ClaimRegistry();
  private readonly cancel = new AbortController();
  private static readonly instances = new Set<KubectlSandbox>();

  /**
   * `pool` is the name of the warm pool a claim draws from: in v1.0.14 a SandboxClaim's
   * `spec.warmPoolRef.name` is its only link to a pool (it has no template field), so the
   * pool is named `review-proof`, like its template.
   */
  constructor(
    opts: {
      namespace?: string;
      pool?: string;
      kubectl?: string;
      spawner?: Spawner;
      now?: () => number;
    } = {}
  ) {
    const prefix = [opts.kubectl ?? "kubectl", "-n", opts.namespace ?? "review-proof"];
    this.env = { sp: opts.spawner ?? nodeSpawner, kube: (...args) => [...prefix, ...args] };
    this.pool = opts.pool ?? "review-proof";
    this.now = opts.now ?? Date.now;
    KubectlSandbox.instances.add(this);
  }

  /** Abort every in-flight proof of every sandbox and delete their outstanding claims. */
  static async releaseAll(): Promise<void> {
    await Promise.all([...KubectlSandbox.instances].map((i) => i.release()));
  }

  /** Abort this sandbox's runs and delete its outstanding claims, in one bounded call. */
  async release(): Promise<void> {
    this.cancel.abort();
    await this.claims.releaseAll(this.env);
  }

  async run(job: SandboxJob, outer?: AbortSignal): Promise<SandboxResult> {
    const signal = outer ? AbortSignal.any([outer, this.cancel.signal]) : this.cancel.signal;
    let claim = "";
    try {
      if (signal.aborted) throw new Skipped("the review was cancelled");
      checkTimeLeft(job, this.now);
      await this.preflight(job);
      claim = await this.createClaim(job, signal);
      const pod = await this.awaitPod(claim, job.claimWaitMs, signal);
      return await this.proveOn(pod, job, signal);
    } catch (err) {
      return skip(
        err instanceof Skipped ? err.message : `sandbox error: ${firstLine(String(err))}`
      );
    } finally {
      if (claim) await this.claims.delete(this.env, claim);
    }
  }

  /** Refuse before a pod is claimed: a revision that is not a plain ref, a path through a symlink. */
  private async preflight(job: SandboxJob): Promise<void> {
    for (const rev of [job.head, job.mergeBase])
      if (!REVISION.test(rev)) throw new Skipped("the revision is not a plain commit or ref");
    const parts = job.req.test.path.split("/");
    const prefixes = parts.map((_, i) => parts.slice(0, i + 1).join("/"));
    const tree = await this.env.sp.run(["git", "ls-tree", job.head, "--", ...prefixes], {
      cwd: job.cwd
    });
    if (tree.code !== 0) throw new Skipped("could not read the head tree");
    if (/^120000 /m.test(tree.output)) throw new Skipped("the test path goes through a symlink");
  }

  private async createClaim(job: SandboxJob, signal?: AbortSignal): Promise<string> {
    const manifest = {
      apiVersion: CLAIM_API,
      kind: CLAIM_KIND,
      metadata: { generateName: "proof-" },
      // A review killed mid-proof never reaches its cleanup: the controller deletes the claim
      // at shutdownTime instead (CRD sandboxclaims v1.0.14, spec.lifecycle).
      spec: {
        warmPoolRef: { name: this.pool },
        lifecycle: { shutdownTime: shutdownTime(job, this.now), shutdownPolicy: "Delete" }
      }
    };
    const r = await this.env.sp.run(this.env.kube("create", "-f", "-", "-o", "name"), {
      input: JSON.stringify(manifest),
      timeoutMs: 30_000,
      ...(signal ? { signal } : {})
    });
    if (r.missing) throw new Skipped("no proof cluster access");
    if (r.code !== 0)
      throw new Skipped(
        NO_ACCESS.test(r.output)
          ? "no proof cluster access"
          : `claim failed: ${firstLine(r.output)}`
      );
    const name = r.output.trim().split("/").pop() ?? "";
    if (!/^[a-z0-9][a-z0-9.-]*$/.test(name)) throw new Skipped("claim failed: no claim name");
    this.claims.add(name);
    return name;
  }

  /** Wait for the claim to be Ready, then resolve the pod behind it. */
  private async awaitPod(claim: string, waitMs: number, signal?: AbortSignal): Promise<string> {
    const secs = Math.max(1, Math.ceil(waitMs / 1000));
    const wait = await this.env.sp.run(
      this.env.kube(
        "wait",
        "--for=condition=Ready",
        `${CLAIM_RESOURCE}/${claim}`,
        `--timeout=${secs}s`
      ),
      { timeoutMs: waitMs + 10_000, ...(signal ? { signal } : {}) }
    );
    if (wait.code !== 0) throw new Skipped(`no pod within ${secs}s`);
    const sandbox = await this.json(
      this.env.kube("get", CLAIM_RESOURCE, claim, "-o", "json"),
      signal
    );
    const sbName = (sandbox.status as { sandbox?: { name?: string } } | undefined)?.sandbox?.name;
    if (!sbName) throw new Skipped("the claim names no sandbox");
    const sb = await this.json(
      this.env.kube("get", SANDBOX_RESOURCE, sbName, "-o", "json"),
      signal
    );
    const notes = (sb.metadata as { annotations?: Record<string, string> } | undefined)
      ?.annotations;
    return notes?.[POD_NAME_ANNOTATION] || sbName;
  }

  private async json(argv: string[], signal?: AbortSignal): Promise<Record<string, unknown>> {
    const r = await this.env.sp.run(argv, { timeoutMs: 30_000, ...(signal ? { signal } : {}) });
    if (r.code !== 0) throw new Skipped(`cluster read failed: ${firstLine(r.output)}`);
    try {
      return JSON.parse(r.output) as Record<string, unknown>;
    } catch {
      throw new Skipped("cluster read failed: not JSON");
    }
  }

  private async proveOn(
    pod: string,
    job: SandboxJob,
    signal?: AbortSignal
  ): Promise<SandboxResult> {
    const headMs = runTimeout(job, this.now);
    if (headMs === null) return skip(NO_TIME, pod);
    try {
      await stageTree(this.env, pod, job.head, job, signal);
    } catch (err) {
      return skip(
        err instanceof Skipped ? err.message : `staging failed: ${firstLine(String(err))}`,
        pod
      );
    }
    const { out: head, full } = await execCheck(
      this.env,
      pod,
      { ...job, timeoutMs: headMs },
      signal
    );
    const result: SandboxResult = { pod, head, headFull: full };
    if (!job.runBase) return result;
    const baseMs = runTimeout(job, this.now);
    if (baseMs === null)
      return { ...result, baseNote: `the merge-base run was skipped: ${NO_TIME}` };
    const base = await this.baseRun(pod, { ...job, timeoutMs: baseMs }, signal);
    return base === undefined ? result : { ...result, base };
  }

  /** The same test at the merge base, when the code under test existed there. */
  private async baseRun(
    pod: string,
    job: SandboxJob,
    signal?: AbortSignal
  ): Promise<RunOutput | "absent" | undefined> {
    try {
      if (!(await existedAtBase(this.env.sp, job))) return "absent";
      await stageTree(this.env, pod, job.mergeBase, job, signal);
      return (await execCheck(this.env, pod, job, signal)).out;
    } catch {
      return undefined; // the head result stands; the tool just has no base to compare
    }
  }
}
