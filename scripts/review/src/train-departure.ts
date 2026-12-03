// When a PR last left the merge train, read from the API. Bounded by time, not count:
// every comment and every closed labelled PR since the oldest label in the queue, all
// pages, so a departure stays visible for as long as it can matter however busy the
// repo is. The pure judgement (whose merge or comment counts) is `lastDeparture`.

import type { DepartureComment, DepartureMerge } from "./train.ts";
import { lastDeparture } from "./train.ts";

export interface DepartureApi {
  /** Every page of a list endpoint. */
  list<T>(path: string): Promise<T[]>;
  get<T>(path: string): Promise<T>;
}

interface ClosedIssue {
  number: number;
  closed_at: string | null;
  pull_request?: unknown;
}

export async function readLastDeparture(
  api: DepartureApi,
  q: { repo: string; label: string; botLogin: string; since: Date }
): Promise<Date | null> {
  const since = encodeURIComponent(q.since.toISOString());
  const label = encodeURIComponent(q.label);
  const [closed, comments] = await Promise.all([
    api.list<ClosedIssue>(
      `repos/${q.repo}/issues?state=closed&labels=${label}&since=${since}&per_page=100`
    ),
    api.list<DepartureComment>(`repos/${q.repo}/issues/comments?since=${since}&per_page=100`)
  ]);
  // `since` filters on update time; only a PR closed since then can be a departure.
  // `merged_by` is only on the single-PR read.
  const merges = await Promise.all(
    closed
      .filter((i) => i.pull_request && i.closed_at && new Date(i.closed_at) >= q.since)
      .map((i) => api.get<DepartureMerge>(`repos/${q.repo}/pulls/${i.number}`))
  );
  return lastDeparture({ botLogin: q.botLogin, merges, comments });
}
