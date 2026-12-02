import type { Edge, Node } from "@xyflow/react";
import type { DecisionSearchEntry, DecisionSearchRound } from "@/types/decision";
import { keptCount, parameterLabel, type SearchTrace, searchIdOf } from "../../../../search";

/** A round's last column has at most this many entries before only the stored ones are drawn. */
export const MAX_TRACKED = 10;
export const COLUMN_WIDTH = 280;
export const NODE_WIDTH = 220;
/** A card's rows: rank, score, and one line per parameter (they wrap), plus a gap. */
export const rowHeight = (parameters: number) => 72 + 18 * Math.max(1, parameters);
export const HEADER_HEIGHT = 64;

export interface CandidateData extends Record<string, unknown> {
  candidate: number;
  ordinal: number | null;
  role: DecisionSearchEntry["role"];
  label: string;
  rank: number;
  of: number;
  score: number | null;
  feasible: boolean;
  kept: boolean;
  last: boolean;
  pick: boolean;
}

export interface GroupData extends Record<string, unknown> {
  count: number;
  /** `kept` went on with the rest; `cut` stopped in this round. */
  fate: "kept" | "cut";
}

export interface RoundData extends Record<string, unknown> {
  index: number;
  scenarios: number;
  line: string;
  complete: boolean;
}

export interface CheckData extends Record<string, unknown> {
  checked: number;
}

export interface SearchGraph {
  nodes: Node[];
  edges: Edge[];
  /** The tallest column, in px: what the canvas must be tall enough to show. */
  height: number;
}

/**
 * The candidates drawn in every round: the last round's, when there are few, else the ones
 * the run stored (live, the top, the infeasible). Everyone else is counted, not drawn.
 */
export function trackedIds(trace: SearchTrace): Set<number> {
  const last = trace.rounds.at(-1);
  if (!last) return new Set();
  const entries =
    last.entries.length <= MAX_TRACKED
      ? last.entries
      : last.entries.filter((e) => e.ordinal !== null);
  return new Set(entries.map((e) => e.candidate));
}

const header = (r: DecisionSearchRound, last: boolean): string => {
  const n = r.entries.length;
  if (!r.complete) return `${n} ranked, stopped part way`;
  return `${n} → ${last ? "top" : "kept"} ${keptCount(r)}`;
};

export const candidateNodeId = (round: number, candidate: number) => `c-${round}-${candidate}`;

/**
 * The search as a graph, one column per round: the tracked candidates placed by their rank
 * with an edge to themselves in the next round, then everyone else as "N others kept" and
 * "N cut". After a finished search, the top go on to the check against live.
 */
export function buildSearchGraph(
  trace: SearchTrace,
  opts: { checked?: number; pickOrdinal?: number | null } = {}
): SearchGraph {
  const tracked = trackedIds(trace);
  const pickId = opts.pickOrdinal == null ? null : searchIdOf(trace, opts.pickOrdinal);
  const nodes: Node[] = [];
  const edges: Edge[] = [];
  let height = 0;
  const parameters = Math.max(
    0,
    ...trace.rounds.flatMap((r) => r.entries.map((e) => Object.keys(e.parameters).length))
  );
  const row = rowHeight(parameters);
  const lastIndex = trace.rounds.length - 1;
  const groupIds: { kept?: string; cut?: string }[] = [];

  trace.rounds.forEach((r, i) => {
    const x = i * COLUMN_WIDTH;
    const last = i === lastIndex;
    nodes.push({
      id: `r-${i}`,
      type: "search-round",
      position: { x, y: 0 },
      data: {
        index: i,
        scenarios: r.scenarios,
        line: header(r, last),
        complete: r.complete
      } satisfies RoundData,
      selectable: false
    });
    let slot = 0;
    const place = () => ({ x, y: HEADER_HEIGHT + slot++ * row });
    r.entries.forEach((e, at) => {
      if (!tracked.has(e.candidate)) return;
      nodes.push({
        id: candidateNodeId(i, e.candidate),
        type: "search-candidate",
        position: place(),
        data: {
          candidate: e.candidate,
          ordinal: e.ordinal,
          role: e.role,
          label: parameterLabel(e.parameters),
          rank: at + 1,
          of: r.entries.length,
          score: e.score.value,
          feasible: e.score.feasible,
          kept: e.kept,
          last,
          pick: e.candidate === pickId
        } satisfies CandidateData
      });
      if (i > 0 && trace.rounds[i - 1].entries.some((p) => p.candidate === e.candidate))
        edges.push({
          id: `e-${e.candidate}-${i}`,
          source: candidateNodeId(i - 1, e.candidate),
          target: candidateNodeId(i, e.candidate),
          data: { candidate: e.candidate }
        });
    });
    const rest = r.entries.filter((e) => !tracked.has(e.candidate));
    const groups: { kept?: string; cut?: string } = {};
    for (const fate of ["kept", "cut"] as const) {
      const count = rest.filter((e) => e.kept === (fate === "kept")).length;
      if (count === 0) continue;
      const id = `g-${fate}-${i}`;
      groups[fate] = id;
      nodes.push({
        id,
        type: "search-group",
        position: place(),
        data: { count, fate } satisfies GroupData,
        selectable: false
      });
    }
    // The rest that went on make up the next round's untracked, kept or cut.
    const before = groupIds[i - 1]?.kept;
    if (before)
      for (const target of [groups.kept, groups.cut])
        if (target) edges.push({ id: `e-${before}-${target}`, source: before, target, data: {} });
    groupIds.push(groups);
    height = Math.max(height, HEADER_HEIGHT + slot * row);
  });

  if (trace.finished && opts.checked !== undefined && lastIndex >= 0) {
    const x = (lastIndex + 1) * COLUMN_WIDTH;
    nodes.push({
      id: "check",
      type: "search-check",
      position: { x, y: HEADER_HEIGHT },
      data: { checked: opts.checked } satisfies CheckData,
      selectable: false
    });
    for (const e of trace.rounds[lastIndex].entries)
      if (e.kept && tracked.has(e.candidate))
        edges.push({
          id: `e-${e.candidate}-check`,
          source: candidateNodeId(lastIndex, e.candidate),
          target: "check",
          data: { candidate: e.candidate }
        });
  }
  return { nodes, edges, height };
}
