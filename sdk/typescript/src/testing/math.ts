// The test context's `ctx.math`, out of `context.ts`: decision runs started, read and
// written against `TestState.decisions`, gated as the host gates them.

import type { OxyMathApi } from "../custom-app/function-context";
import type {
  DecisionDetail,
  DecisionDetailRow,
  DecisionLiveParameters,
  DecisionLiveRow,
  DecisionRun
} from "../decision";
import type { HostOpImpl } from "./context";
import type { FunctionGates } from "./gates";
import { type HostOp, REFUSALS, SURFACES } from "./host-contract";
import { refuse } from "./host-error";

/** The fake `ctx.math`'s store: see `TestState.decisions`. */
export interface DecisionsState {
  started: DecisionStart[];
  runs: Map<string, DecisionRun>;
  live: DecisionLiveParameters;
  /** The runs `ctx.math.latestRun` chooses from, oldest first: the newest of a mode wins. */
  latest: DecisionRun[];
  /** Each run's kept detail rows, by run id, for `ctx.math.detail`; a run with none is `DecisionNotFound`. */
  details: Map<string, DecisionDetailRow[]>;
}

/** One `ctx.math.simulate` / `optimize` the function made. */
export interface DecisionStart {
  runId: string;
  op: "math.simulate" | "math.optimize";
  args: Record<string, unknown>;
}

/** No runs started or registered, and an empty live store. */
export function emptyDecisions(): DecisionsState {
  return {
    started: [],
    runs: new Map(),
    live: { values: [], overrides: [] },
    latest: [],
    details: new Map()
  };
}

/** What the fake `ctx.math` reads from the test context it is built in. */
export interface MathDeps {
  op: (name: HostOp, args: Record<string, unknown>, impl: HostOpImpl) => Promise<unknown>;
  gates: FunctionGates;
  decisions: DecisionsState;
  /** The app the context runs as: the owner of the live rows it writes. */
  app: string;
}

/**
 * `ctx.math` as `__buildCtx` binds it: one op per member, `simulate` and
 * `optimize` packing `name` with their options. A start answers a fresh run
 * id and is kept in `decisions.started`; nothing runs.
 */
export function fakeMath(deps: MathDeps): OxyMathApi {
  const { op, gates, decisions } = deps;
  const start = (name: "math.simulate" | "math.optimize", args: Record<string, unknown>) =>
    op(name, args, (a) => {
      if (!gates.decisions) throw refuse(SURFACES.math, REFUSALS.decisions);
      const runId = `00000000-0000-4000-8000-${String(decisions.started.length + 1).padStart(12, "0")}`;
      decisions.started.push({ runId, op: name, args: a });
      return { runId };
    }) as Promise<{ runId: string }>;
  return {
    simulate: (name, opts) => start("math.simulate", { ...opts, name: String(name) }),
    optimize: (name, opts) => start("math.optimize", { ...opts, name: String(name) }),
    run: (runId) =>
      op("math.run", { runId: String(runId) }, (a) => {
        if (!gates.decisions) throw refuse(SURFACES.math, REFUSALS.decisions);
        const run = decisions.runs.get(String(a.runId));
        if (!run)
          throw refuse(SURFACES.math, REFUSALS.decisionRunNotFound, { run_id: String(a.runId) });
        return run;
      }) as Promise<DecisionRun>,
    latestRun: (name, opts) =>
      op("math.latestRun", { ...opts, name: String(name) }, (a) => {
        if (!gates.decisions) throw refuse(SURFACES.math, REFUSALS.decisions);
        const found = decisions.latest.filter(
          (r) => r.run.decision === a.name && r.run.mode === a.mode
        );
        return found[found.length - 1] ?? null;
      }) as Promise<DecisionRun | null>,
    detail: (runId, opts) =>
      op("math.detail", { ...opts, runId: String(runId) }, (a) => {
        if (!gates.decisions) throw refuse(SURFACES.math, REFUSALS.decisions);
        const rows = decisions.details.get(String(a.runId));
        if (!rows)
          throw refuse(SURFACES.math, REFUSALS.decisionRunNotFound, { run_id: String(a.runId) });
        const limit = Math.min(Math.max(Number(a.limit ?? 10_000), 1), 10_000);
        const matched = rows.filter(
          (r) =>
            (a.candidate === undefined || r.candidate === a.candidate) &&
            (a.entity === undefined || r.entity === a.entity) &&
            (a.field === undefined || r.field === a.field)
        );
        return {
          rows: matched.slice(0, limit),
          truncated: matched.length > limit,
          detail_status: `written: ${rows.length} rows`,
          reach: null
        };
      }) as Promise<DecisionDetail>,
    liveParameters: (name) =>
      op("math.liveParameters", { name: String(name) }, () => {
        if (!gates.decisions) throw refuse(SURFACES.math, REFUSALS.decisions);
        const { values, overrides } = decisions.live;
        return { values: [...values], overrides: [...overrides] };
      }) as Promise<DecisionLiveParameters>,
    setLiveParameters: (name, write) =>
      op("math.setLiveParameters", { ...write, name: String(name) }, () => {
        if (!gates.decisions) throw refuse(SURFACES.math, REFUSALS.decisions);
        return writeLive(decisions, deps.app, write ?? {});
      }) as Promise<{ written: number; removed: number }>
  };
}

/**
 * `setLiveParameters` on the fake's store, as this app: upserts by (entity, parameter),
 * then removes this app's own rows. The lever-ownership and bounds checks are the
 * platform's; the fake does not know the decision file.
 */
function writeLive(
  decisions: MathDeps["decisions"],
  app: string,
  write: Parameters<OxyMathApi["setLiveParameters"]>[1]
) {
  const updatedAt = new Date().toISOString();
  const upsert = (rows: DecisionLiveRow[], add: typeof write.values = []) => {
    for (const r of add) {
      const at = rows.findIndex((x) => x.entity === r.entity && x.parameter === r.parameter);
      const row = { ...r, app, updatedAt };
      if (at >= 0) rows[at] = row;
      else rows.push(row);
    }
    return add.length;
  };
  const drop = (rows: DecisionLiveRow[], keys: { entity: string; parameter: string }[] = []) => {
    let n = 0;
    for (const k of keys) {
      const at = rows.findIndex(
        (x) => x.entity === k.entity && x.parameter === k.parameter && x.app === app
      );
      if (at >= 0) {
        rows.splice(at, 1);
        n++;
      }
    }
    return n;
  };
  const live = decisions.live;
  const written = upsert(live.values, write.values) + upsert(live.overrides, write.overrides);
  const removed =
    drop(live.values, write.remove?.values) + drop(live.overrides, write.remove?.overrides);
  return { written, removed };
}
