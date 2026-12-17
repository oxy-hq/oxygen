#!/usr/bin/env node
// Run ONE proof through the real machinery and show every step: the finding's test goes into
// `handleProve` (ledger -> KubectlSandbox -> judge -> record) against whatever cluster the current
// kubeconfig points at, and the finding is then rendered as `promote` mode would post it.
//
//   node scripts/review/eval/proof-smoke.ts --repo <git dir> --base <sha> --head <sha> \
//     --check vitest --file <test path> --test-file <local test source> \
//     --predicted <text> --finding <one line> [--expect reproduced] [--namespace review-proof] \
//     [--pool review-proof] [--crate <name> --filter <nextest filterset>]   (rust_unit only)
//
// The model's part is scripted: the test and the prediction come from the flags. Everything after
// that is production code: the claim, the pod, staging, the head and merge-base runs, the verdict.
//
// Two uses: the demo on a kind cluster (proof-image/kind-demo.sh), and the phase 0 smoke test on
// oxy-ci, run once the pool is up and before anything depends on it (design, "Where it runs").
// Exit 0 iff the outcome is --expect (default reproduced), so a pool that cannot run a proof, or a
// test that does not fail on --head, fails it. --repo must be checked out at --head: the request
// is validated against that working tree, as the review validates it against its own checkout.

import { existsSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { parseArgs } from "node:util";
import type { ProofMode, ProofRecord } from "../src/proof.ts";
import {
  CLAIM_RESOURCE,
  KubectlSandbox,
  nodeSpawner,
  type ProcOptions,
  type ProcResult,
  type Spawner
} from "../src/proof-sandbox.ts";
import { handleProve, ProofLedger } from "../src/proof-tool.ts";
import { renderInline } from "../src/render.ts";
import type { Finding } from "../src/types.ts";

const MODE: ProofMode = "promote";
const OUTCOMES = ["reproduced", "inconclusive", "not_reproduced", "skipped"];

interface Opts {
  repo: string;
  base: string;
  head: string;
  check: string;
  file: string;
  testFile: string;
  predicted: string;
  finding: string;
  expect: string;
  namespace: string;
  pool: string;
  crate: string;
  filter: string;
}

const say = (s = ""): void => console.log(s);
const step = (n: number, s: string): void => say(`\n== ${n}. ${s}`);
const indent = (s: string, n = 6): string =>
  s
    .split("\n")
    .map((l) => `${" ".repeat(n)}| ${l}`)
    .join("\n");

function parse(argv: string[]): Opts {
  const { values: v } = parseArgs({
    args: argv,
    options: {
      repo: { type: "string" },
      base: { type: "string" },
      head: { type: "string" },
      check: { type: "string" },
      file: { type: "string" },
      "test-file": { type: "string" },
      predicted: { type: "string" },
      finding: { type: "string" },
      expect: { type: "string", default: "reproduced" },
      namespace: { type: "string", default: "review-proof" },
      pool: { type: "string", default: "review-proof" },
      crate: { type: "string", default: "" },
      filter: { type: "string", default: "" }
    }
  });
  const need = (k: keyof typeof v): string => {
    const x = v[k];
    if (typeof x !== "string" || !x) throw new Error(`--${k} is required`);
    return x;
  };
  const opts: Opts = {
    repo: need("repo"),
    base: need("base"),
    head: need("head"),
    check: need("check"),
    file: need("file"),
    testFile: need("test-file"),
    predicted: need("predicted"),
    finding: need("finding"),
    expect: String(v.expect),
    namespace: String(v.namespace),
    pool: String(v.pool),
    crate: String(v.crate),
    filter: String(v.filter)
  };
  if (!["vitest", "rust_unit"].includes(opts.check)) throw new Error("--check: vitest|rust_unit");
  if (!OUTCOMES.includes(opts.expect)) throw new Error(`--expect: ${OUTCOMES.join("|")}`);
  return opts;
}

/** The nearest directory at or above the test file that holds a package.json. */
function packageOf(repo: string, file: string): string {
  for (let d = dirname(file); d && d !== "."; d = dirname(d))
    if (existsSync(join(repo, d, "package.json"))) return d;
  throw new Error(`no package.json above ${file} in ${repo}`);
}

/** The raw `prove` arguments the model would send, built from the flags. */
function requestFor(o: Opts): Record<string, unknown> {
  const content = readFileSync(o.testFile, "utf8");
  if (o.check === "vitest")
    return {
      cid: "C1",
      test: { path: o.file, content, apply: "create" },
      check: { kind: "vitest", package: packageOf(o.repo, o.file), file: o.file },
      predicted: o.predicted
    };
  return {
    cid: "C1",
    test: { path: o.file, content, apply: "append" },
    check: { kind: "rust_unit", crate: o.crate, filter: o.filter },
    predicted: o.predicted
  };
}

interface Trace {
  nextRev: number;
  label: string;
}

const shown = (argv: readonly string[]): string => {
  const line = argv.join(" ").replace(/\s*\n\s*/g, " ");
  return line.length > 180 ? `${line.slice(0, 177)}...` : line;
};

/** Print what a finished call tells a reader: the claim, the pod, the check's own output. */
async function report(base: Spawner, argv: readonly string[], r: ProcResult, t: Trace) {
  const first = r.output.trim().split("\n")[0] ?? "";
  if (argv.includes("create")) say(`      claim created: ${first}`);
  else if (argv.includes("wait")) {
    say(`      ${first}`);
    if (r.code === 0) await livePods(base, argv, t);
  } else if (argv.includes("timeout")) {
    say(`      ${t.label} run exited ${r.code}${r.timedOut ? " (timed out)" : ""}; output:`);
    say(indent(r.output.trim().split("\n").slice(-30).join("\n")));
  } else if (r.code !== 0) say(`      exit ${r.code}: ${first}`);
}

/**
 * The claims at the moment this one is Ready, so the demo shows what the run holds. Claims, not
 * pods: the claimer role may list claims but not pods, and the smoke runs with that role.
 */
async function livePods(base: Spawner, waitArgv: readonly string[], t: Trace): Promise<void> {
  const ns = waitArgv[waitArgv.indexOf("-n") + 1] ?? "default";
  const kubectl = waitArgv[0] ?? "kubectl";
  const claims = await base.run([kubectl, "-n", ns, "get", CLAIM_RESOURCE, "-o", "wide"]);
  say(`      claims while this one is live (${t.label} not yet staged):`);
  say(indent(claims.output.trim()));
}

/** The real spawner, with each kubectl and git call it makes printed and its result summarised. */
function tracing(base: Spawner, t: Trace): Spawner {
  return {
    async run(argv: readonly string[], opts?: ProcOptions) {
      say(`   $ ${shown(argv)}`);
      const r = await base.run(argv, opts);
      await report(base, argv, r, t);
      return r;
    },
    async pipe(from: readonly string[], to: readonly string[], opts?: ProcOptions) {
      t.label = t.nextRev++ === 0 ? "head" : "base";
      say(`   $ ${shown(from)} | ${shown(to)}   (staging the ${t.label} tree)`);
      const r = await base.pipe(from, to, opts);
      if (r.code !== 0) say(`      exit ${r.code}: ${r.output.trim().split("\n")[0]}`);
      return r;
    }
  };
}

/** Claims left in the namespace, polled briefly: the claim is deleted without waiting. */
async function claimsLeft(o: Opts): Promise<string[]> {
  let names: string[] = [];
  for (let i = 0; i < 15; i++) {
    const r = await nodeSpawner.run(
      ["kubectl", "-n", o.namespace, "get", CLAIM_RESOURCE, "-o", "name"],
      { timeoutMs: 30_000 }
    );
    names = r.output.trim().split("\n").filter(Boolean);
    if (r.code !== 0 || !names.length) return names;
    await new Promise((res) => setTimeout(res, 1000));
  }
  return names;
}

function describe(rec: ProofRecord): string {
  return JSON.stringify(
    {
      outcome: rec.outcome,
      reason: rec.reason,
      pod: rec.pod,
      base: rec.base ?? null,
      command: rec.command,
      test: rec.test.path,
      digest: rec.digest.slice(0, 16),
      ms: rec.ms
    },
    null,
    2
  );
}

function findingFor(o: Opts, rec: ProofRecord): Finding {
  return {
    id: "F1",
    title: o.finding,
    file: o.file.replace(/\.test\.(tsx?)$/, ".$1"),
    line: 1,
    end_line: null,
    severity: "should_fix",
    category: "correctness",
    confidence: 0.9,
    lens: "general",
    sources: ["general"],
    rule: null,
    status: "open",
    first: o.head,
    reasoning: "Scripted by proof-smoke: the finding and its test are inputs, the proof is real.",
    proof: rec
  };
}

async function main(): Promise<number> {
  const o = parse(process.argv.slice(2));
  say(`proof-smoke: ${o.finding}`);
  say(`  repo ${o.repo}  base ${o.base.slice(0, 12)}  head ${o.head.slice(0, 12)}`);
  say(`  check ${o.check}  test ${o.file}  namespace ${o.namespace}  pool ${o.pool}`);
  const ledger = new ProofLedger({ maxPerRound: 1 });
  const runner = new KubectlSandbox({
    namespace: o.namespace,
    pool: o.pool,
    spawner: tracing(nodeSpawner, { nextRev: 0, label: "head" })
  });
  step(1, "prove: claim a pod, stage the head, run the test, stage the merge base, run it again");
  const answer = await handleProve(
    {
      ledger,
      runner,
      head: o.head,
      mergeBase: o.base,
      cwd: o.repo,
      timeoutMs: 300_000,
      claimWaitMs: 120_000,
      mode: MODE,
      files: { exists: (p) => existsSync(join(o.repo, p)) }
    },
    requestFor(o)
  );
  step(2, "what the verifier model is told (promote mode)");
  say(indent(answer));
  const rec = ledger.get("C1");
  if (!rec) throw new Error("the ledger holds no record");
  step(3, "the record");
  say(describe(rec));
  step(4, "claims left in the namespace");
  const left = await claimsLeft(o);
  say(left.length ? `   STILL THERE: ${left.join(" ")}` : "   none: the claim was deleted");
  step(5, "the finding as promote mode posts it");
  say(renderInline(findingFor(o, rec), { proof: true }));
  const ok = rec.outcome === o.expect;
  say(
    `\nproof-smoke: outcome ${rec.outcome}, expected ${o.expect}, pod time ${rec.ms} ms: ${ok ? "OK" : "FAILED"}`
  );
  return ok ? 0 : 1;
}

main().then(
  (code) => process.exit(code),
  (err) => {
    console.error(`proof-smoke: ${err instanceof Error ? err.message : String(err)}`);
    process.exit(2);
  }
);
