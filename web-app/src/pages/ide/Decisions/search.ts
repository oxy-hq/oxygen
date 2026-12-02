import type { DecisionSearchRound, DecisionSearchView, ParameterValue } from "@/types/decision";
import { formatValue } from "./format";

export type SearchTrace = NonNullable<DecisionSearchView["trace"]>;

/** One step of a candidate's way through the search. */
export interface JourneyStep {
  round: number;
  scenarios: number;
  /** 1-based place in the round, best first. */
  rank: number;
  of: number;
  kept: boolean;
  last: boolean;
}

/** `ship_qty=8, coverDays=3`. */
export function parameterLabel(params: Record<string, ParameterValue>): string {
  return Object.entries(params)
    .map(([k, v]) => `${k}=${formatValue(v)}`)
    .join(", ");
}

export const keptCount = (r: DecisionSearchRound) => r.entries.filter((e) => e.kept).length;

/** What each round did, in a phrase: `64 on 20 scenarios → kept 32`. */
export function roundLine(r: DecisionSearchRound, last: boolean): string {
  const n = r.entries.length;
  const head = `${n} candidate${n === 1 ? "" : "s"} on ${r.scenarios} scenario${r.scenarios === 1 ? "" : "s"}`;
  if (!r.complete) return `${head}, stopped part way`;
  return `${head} → ${last ? "top" : "kept"} ${keptCount(r)}`;
}

/** Every round the candidate the search calls `candidate` was ranked in. */
export function journeyOf(trace: SearchTrace, candidate: number): JourneyStep[] {
  const out: JourneyStep[] = [];
  trace.rounds.forEach((r, i) => {
    const at = r.entries.findIndex((e) => e.candidate === candidate);
    if (at < 0) return;
    out.push({
      round: i + 1,
      scenarios: r.scenarios,
      rank: at + 1,
      of: r.entries.length,
      kept: r.entries[at].kept,
      last: i === trace.rounds.length - 1
    });
  });
  return out;
}

/** The search's id of the stored candidate `ordinal`, if the trace has it. */
export function searchIdOf(trace: SearchTrace, ordinal: number): number | null {
  for (const r of trace.rounds)
    for (const e of r.entries) if (e.ordinal === ordinal) return e.candidate;
  return null;
}
