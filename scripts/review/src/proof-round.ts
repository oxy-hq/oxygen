// Proof runs inside a round: whether the verify pass is offered the `prove` tool, what that
// reserves from the budget, and how the ledger it fills becomes the round's record. The tool,
// the sandbox and the verdict are proof-tool.ts, proof-sandbox.ts and proof.ts; this file is the
// wiring, kept out of round.ts so that file stays under its size limit.
//
// With the mode `off` (the default) none of this has an effect: the lane is the verify pass's
// own cap, the pass gets no extra options, the prompt has no proof block and nothing is
// recorded, so a round is what it was before proofs. The tool modules are imported only when a
// proof can actually run, so an `off` round never loads the SDK's MCP server code.

import { existsSync } from "node:fs";
import { join } from "node:path";
import type { McpServerConfig } from "@anthropic-ai/claude-agent-sdk";
import * as config from "../config.ts";
import { severityRank } from "./findings.ts";
import type { Budget } from "./passes.ts";
import type { ProofMode, ProofRecord } from "./proof.ts";
import type { SandboxRunner } from "./proof-sandbox.ts";
import type { ProofLedger, ProofToolOptions } from "./proof-tool.ts";
import type { Candidate, ProofRounds } from "./types.ts";

/** What a round is told about proofs: the mode, and (for tests) what stands in for the cluster. */
export interface ProofConfig {
  mode: ProofMode;
  /** Replaces the kubectl sandbox: how a test stands in for the cluster. */
  runner?: SandboxRunner;
  /** Replaces the SDK server around the tool, so a test can reach the tool's options. */
  serverFor?: (opts: ProofToolOptions) => McpServerConfig;
}

/** A `ProofConfig` plus what a proof run needs to know about the checkout. */
export interface ProofSetup extends ProofConfig {
  head: string;
  mergeBase: string;
  cwd: string;
  /** When the round began (epoch ms): the proof deadline is measured from it. */
  startedAt: number;
}

export interface VerifyLane {
  /** What the verify pass is capped at, and what was reserved for it. */
  cap: number;
  /** The most proofs the prompt offers; absent when the pass has no tool. */
  proofMax: number | undefined;
  /** Spread into the pass's options: empty unless it has the tool. */
  pass: { mcp?: Record<string, McpServerConfig>; extraTools?: string[] };
  ledger: ProofLedger | undefined;
  /** Why proofs were on but not offered, for Coverage. */
  note: string | undefined;
}

export const NO_PROOF_BUDGET = "no budget for proofs";

const worthProving = (c: Candidate): boolean =>
  severityRank(c.severity) >= severityRank("should_fix");

const checkoutFiles = (cwd: string): ProofToolOptions["files"] => ({
  exists: (p) => existsSync(join(cwd, p))
});

/**
 * Reserve the verify pass's budget, with room for proofs when the mode is on and a candidate
 * could be proved. Proofs need `verify + proof` reserved together; when that does not fit, the
 * pass runs on `verify` alone without the tool and says so. Null: not even `verify` fits.
 */
export async function reserveVerify(
  candidates: readonly Candidate[],
  budget: Budget,
  setup: ProofSetup | undefined
): Promise<VerifyLane | null> {
  const plain = (note?: string): VerifyLane | null =>
    budget.tryReserve(config.BUDGET.verify)
      ? { cap: config.BUDGET.verify, proofMax: undefined, pass: {}, ledger: undefined, note }
      : null;
  if (!setup || setup.mode === "off" || !candidates.some(worthProving)) return plain();
  const cap = config.BUDGET.verify + config.BUDGET.proof;
  if (!budget.tryReserve(cap)) return plain(NO_PROOF_BUDGET);
  try {
    return await withTool(cap, setup);
  } catch {
    // Proofs are an extra: a module that will not load must not cost the verifier its run.
    budget.settle(cap, 0);
    return plain("proofs unavailable");
  }
}

async function withTool(cap: number, setup: ProofSetup): Promise<VerifyLane> {
  const { ProofLedger, PROVE_TOOL, proofServer } = await import("./proof-tool.ts");
  const { KubectlSandbox } = await import("./proof-sandbox.ts");
  const ledger = new ProofLedger({ maxPerRound: config.PROOF_MAX_PER_ROUND });
  const server = (setup.serverFor ?? proofServer)({
    ledger,
    runner: setup.runner ?? new KubectlSandbox(),
    head: setup.head,
    mergeBase: setup.mergeBase,
    cwd: setup.cwd,
    timeoutMs: config.PROOF_TIMEOUT_MS,
    claimWaitMs: config.PROOF_CLAIM_WAIT_MS,
    deadlineAt: setup.startedAt + config.PROOF_DEADLINE_MS,
    mode: setup.mode,
    files: checkoutFiles(setup.cwd)
  });
  return {
    cap,
    proofMax: config.PROOF_MAX_PER_ROUND,
    pass: { mcp: { proof: server }, extraTools: [PROVE_TOOL] },
    ledger,
    note: undefined
  };
}

/**
 * The ledger's records for the candidates of this round, or undefined when it holds none.
 * Only the ledger is read: a verdict the model wrote about a proof is not a record of one.
 */
export function recordsOf(
  lane: Pick<VerifyLane, "ledger">,
  candidates: readonly Candidate[]
): Map<string, ProofRecord> | undefined {
  if (!lane.ledger) return undefined;
  const cids = new Set(candidates.map((c) => c.cid));
  const mine = [...lane.ledger.all()].filter(([cid]) => cids.has(cid));
  return mine.length ? new Map(mine) : undefined;
}

/** The round's record of its proofs: how many calls, how long, how each ended. */
export function summarize(
  proofs: ReadonlyMap<string, ProofRecord> | undefined
): ProofRounds | undefined {
  if (!proofs?.size) return undefined;
  const outcomes: ProofRounds["outcomes"] = {};
  let ms = 0;
  for (const p of proofs.values()) {
    outcomes[p.outcome] = (outcomes[p.outcome] ?? 0) + 1;
    ms += p.ms;
  }
  return { runs: proofs.size, ms, outcomes };
}
