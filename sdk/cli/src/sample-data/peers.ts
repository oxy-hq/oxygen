/**
 * The peer comparison: each thing of one sort held against the middle of the
 * others, in the shape of the platform's `semantic/cohort`.
 */

import type { Rows } from "../local-app/answers.js";
import type { DataModel } from "./data-model.js";
import type { Question } from "./questions.js";
import { Refused } from "./refused.js";

/** What a page sends. */
export interface PeerQuestion {
  entity: string;
  measure: string;
  cohort?: string;
  statistic?: string;
  time_dimension: string;
  period: [from: string, to: string];
}

interface Subject {
  key: string;
  value: number;
  baseline: number;
  gap: number;
  peers: string[];
  peer_count: number;
  sufficient: boolean;
}

/** Fewer peers than this say little about what is usual. */
const ENOUGH = 3;

const STATISTICS: Record<string, (sorted: number[]) => number> = {
  median: (sorted) => {
    const [low, high] = [sorted[(sorted.length - 1) >> 1], sorted[sorted.length >> 1]];
    return ((low ?? 0) + (high ?? 0)) / 2;
  },
  p75: (sorted) => sorted[Math.floor((sorted.length - 1) * 0.75)] ?? 0,
  best_peer: (sorted) => sorted.at(-1) ?? 0
};

function subjectsOf(values: Array<[key: string, value: number]>, statistic: string): Subject[] {
  const middle = STATISTICS[statistic] as (sorted: number[]) => number;
  return values.map(([key, value]) => {
    const peers = values.filter(([other]) => other !== key);
    const baseline = middle(peers.map(([, one]) => one).sort((a, b) => a - b));
    return {
      key,
      value,
      baseline,
      gap: value - baseline,
      peers: peers.map(([other]) => other),
      peer_count: peers.length,
      sufficient: peers.length >= ENOUGH
    };
  });
}

/** The dimension that holds the key of `entity` in the view of the measure. */
function keyOf(model: DataModel, { entity, measure }: PeerQuestion): string {
  const [name = ""] = measure.split(".");
  const view = model.views.get(name);
  const named = view?.entities.find((one) => one.name === entity);
  const key = named?.keys[0];
  if (key) return `${name}.${key}`;
  throw new Refused(
    `cohort measure view \`${name}\` does not declare entity \`${entity}\``,
    "cohort_not_resolved"
  );
}

export async function comparePeers(
  question: PeerQuestion,
  model: DataModel,
  ask: (question: Question) => Promise<Rows>
): Promise<unknown> {
  const { entity, measure, period, statistic = "median" } = question;
  if (!STATISTICS[statistic]) {
    throw new Refused(
      `unknown statistic \`${statistic}\` — expected one of median, p75, best_peer`,
      "invalid_statistic"
    );
  }
  const topic = [...model.topics.values()].find(({ views }) =>
    views.includes(measure.split(".")[0] ?? "")
  );
  const { rows } = await ask({
    topic: topic?.name,
    dimensions: [keyOf(model, question)],
    measures: [measure],
    filters: [
      { field: question.time_dimension, op: "in_date_range", from: period[0], to: period[1] }
    ]
  });
  const values = rows.flatMap(
    ([key, value]): Array<[string, number]> =>
      value === null ? [] : [[String(key), Number(value)]]
  );
  return {
    entity,
    cohort: question.cohort?.split(".").at(-1) ?? "",
    measure,
    statistic,
    period,
    band_window: period,
    subjects: subjectsOf(values, statistic),
    excluded: []
  };
}
