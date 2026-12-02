import type { DecisionDetailView } from "@/types/decision";

type DetailRow = DecisionDetailView["rows"][number];

/** One entity's field over the steps: the candidate's band and the live p50 beside it. */
export interface StepSeries {
  steps: number[];
  p05: (number | null)[];
  p50: (number | null)[];
  p95: (number | null)[];
  /** The live parameters' p50 at each step; `null` where live kept none. */
  live: (number | null)[];
}

/** Every entity and every field the rows carry, sorted. */
export function axesOf(rows: DetailRow[]): { entities: string[]; fields: string[] } {
  const entities = new Set<string>();
  const fields = new Set<string>();
  for (const r of rows) {
    entities.add(r.entity);
    fields.add(r.field);
  }
  return { entities: [...entities].sort(), fields: [...fields].sort() };
}

const q = (r: DetailRow | undefined, k: string) => r?.quantiles[k] ?? null;

/** `entity`'s `field` per step, from the candidate's rows and the live rows. */
export function stepSeries(
  rows: DetailRow[],
  live: DetailRow[],
  entity: string,
  field: string
): StepSeries {
  const pick = (rs: DetailRow[]) =>
    new Map(rs.filter((r) => r.entity === entity && r.field === field).map((r) => [r.t, r]));
  const mine = pick(rows);
  const theirs = pick(live);
  const steps = [...mine.keys()].sort((a, b) => a - b);
  return {
    steps,
    p05: steps.map((t) => q(mine.get(t), "p05")),
    p50: steps.map((t) => q(mine.get(t), "p50")),
    p95: steps.map((t) => q(mine.get(t), "p95")),
    live: steps.map((t) => q(theirs.get(t), "p50"))
  };
}
