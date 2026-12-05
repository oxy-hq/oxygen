// One semantic query's request: the body, the page's boot answer when it holds
// one, else the fetch. Kept out of react.tsx, which is already large.

import { claimBoot, noteQuery, semanticQueryKey } from "./boot-store";
import { apiErrorFromResponse } from "./errors";
import type { Fetcher } from "./query-cache";
import { checkRows } from "./query-cache";

export type SemanticRows = {
  columns: string[];
  rows: unknown[][];
  truncated: boolean;
  sql?: string;
};

interface SemanticInput {
  topic: string;
  dimensions?: string[];
  measures?: string[];
  time_dimensions?: unknown[];
  filters?: unknown[];
  limit?: number;
  scope?: "reach";
}

export function loadSemanticRows(args: {
  fetcher: Fetcher;
  projectId: string;
  appId?: string | null;
  input: SemanticInput;
  debug: boolean;
  /** False on a refetch: boot answers the first run only. */
  useBoot: boolean;
  signal: AbortSignal;
}): Promise<SemanticRows> {
  const { fetcher, projectId, appId, input, debug, useBoot, signal } = args;
  // `v: 1` is the customer-apps-platform body versioning convention
  // (see custom_apps_gates.rs::parse_versioned_body). Pinning it
  // here means a future v2 server can reject this stale client
  // cleanly instead of silently misinterpreting it.
  const bodyObj = {
    v: 1,
    topic: input.topic,
    dimensions: input.dimensions ?? [],
    measures: input.measures ?? [],
    time_dimensions: input.time_dimensions ?? [],
    filters: input.filters ?? [],
    ...(input.limit != null ? { limit: input.limit } : {}),
    ...(input.scope ? { scope: input.scope, ...(appId ? { app: appId } : {}) } : {})
  };
  const url = `/api/projects/${projectId}/semantic-query${debug ? "?debug=1" : ""}`;
  const fetchRows = (): Promise<SemanticRows> =>
    fetcher(url, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(bodyObj),
      signal
    }).then(async (resp) => {
      if (!resp.ok) {
        throw await apiErrorFromResponse(resp);
      }
      // Checked before mapping, as useQuery's reads are: a 200 without rows is
      // a failed read with a message, not `rows.map` of undefined.
      return checkRows<SemanticRows>(
        await resp.json().catch((e: unknown) => {
          if (e instanceof SyntaxError) return undefined;
          throw e;
        }),
        resp.status
      );
    });

  // A debug request asks for more than boot fetched, so it never uses boot.
  const id = semanticQueryKey(projectId, bodyObj);
  const booted = useBoot && !debug ? claimBoot(id) : Promise.resolve(undefined);
  const rowsP = booted.then((b) => (b ? checkRows<SemanticRows>(b.body, b.status) : fetchRows()));
  if (!debug) noteQuery(projectId, { id, kind: "semantic", body: bodyObj }, rowsP);
  return rowsP;
}
