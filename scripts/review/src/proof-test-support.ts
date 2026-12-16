// Shared by the KubectlSandbox tests: a fake spawner standing in for kubectl and git.
import type { ProcOptions, ProcResult, SandboxJob, Spawner } from "./proof-sandbox.ts";

export const PREDICTED = "assertion `left == right` failed";

export interface Call {
  argv: readonly string[];
  opts: ProcOptions | undefined;
  piped?: readonly string[];
}
export const sandboxJob = (o: Partial<SandboxJob> = {}): SandboxJob => ({
  head: "a".repeat(40),
  mergeBase: "b".repeat(40),
  cwd: "/repo",
  req: {
    cid: "C1",
    test: {
      path: "crates/kernel/authz/src/lib.rs",
      content: "#[cfg(test)] mod p {}",
      apply: "append"
    },
    check: { kind: "rust_unit", crate: "oxy-authz", filter: "test(p)" },
    predicted: PREDICTED
  },
  timeoutMs: 5000,
  claimWaitMs: 1000,
  runBase: false,
  ...o
});
export const done = (
  output = "",
  code: number | null = 0,
  extra: Partial<ProcResult> = {}
): ProcResult => ({
  code,
  output,
  timedOut: false,
  missing: false,
  ...extra
});

/** The answer to a kubectl/git call by its shape, when no test overrides it. */
function defaultReply(a: readonly string[]): ProcResult {
  if (a[0] === "git") return done("");
  if (a.includes("create")) return done("sandboxclaim.extensions.agents.x-k8s.io/proof-x7k2p\n");
  if (a.includes("wait")) return done("condition met");
  if (a.includes("timeout")) return done("test result: FAILED\n" + PREDICTED, 101);
  return done(readReply(a));
}

/** `kubectl get` of a claim or a sandbox; anything else is an empty success. */
function readReply(a: readonly string[]): string {
  if (!a.includes("get")) return "";
  if (a.includes("sandboxclaims.extensions.agents.x-k8s.io"))
    return JSON.stringify({ status: { sandbox: { name: "sb-1" } } });
  if (a.includes("sandboxes.agents.x-k8s.io"))
    return JSON.stringify({
      metadata: { annotations: { "agents.x-k8s.io/pod-name": "pool-pod-9" } }
    });
  return "";
}

/** Answers each kubectl/git call by its shape; `onCall` can override any answer or throw. */
export function fakeSpawner(onCall?: (c: Call) => ProcResult | undefined) {
  const calls: Call[] = [];
  const answer = (c: Call): ProcResult => onCall?.(c) ?? defaultReply(c.argv);
  const sp: Spawner = {
    async run(argv, opts) {
      const c = { argv, opts };
      calls.push(c);
      return answer(c);
    },
    async pipe(from, to, opts) {
      const c = { argv: to, opts, piped: from };
      calls.push(c);
      return answer(c);
    }
  };
  return { sp, calls };
}
export const deletes = (calls: Call[]) => calls.filter((c) => c.argv.includes("delete"));
