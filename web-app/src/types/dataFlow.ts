/**
 * `GET /api/customer-apps/data-flow` — one org's declared data flow: ingestion
 * sources, Airway pipelines, stores (Airhouse and OLTP schemas, named databases)
 * and the custom apps that write, ship and watch them. Mirrors
 * `crates/custom-apps/api/src/admin/apps/data_flow.rs`.
 */

export type DataFlowNodeType =
  | "source"
  | "pipeline"
  | "store"
  | "schema"
  | "table"
  | "app"
  | "function";

/** Which way the data moves along an edge, and who moves it. */
export type DataFlowEdgeKind = "reads" | "writes" | "triggers" | "ships" | "calls" | "publishes";

/** Why the platform would refuse what an edge declares. */
export type DataFlowEdgeProblem =
  | "app_not_found"
  | "function_not_found"
  | "not_callable"
  | "not_in_catalog"
  | "never_published";

export type DataFlowLevel = "schema" | "table";

/**
 * How a `ships` edge is syncing. `notLive`: its app was never promoted, so capture
 * is not installed and nothing ships (no mark fields, no holds). Otherwise, worst
 * first: `off` (the org's `oltp_changes` flag is off), `held` (its writer or a
 * table it carries is held), `failing` (the last pass failed and the relay is
 * backed off), `stale` (changes waiting past 5 min beyond the org's interval),
 * `waiting`, `idle`.
 */
export type DataFlowSyncState =
  | "notLive"
  | "off"
  | "held"
  | "failing"
  | "stale"
  | "waiting"
  | "idle";

/** A hold on what a `ships` edge carries; `table` is null for the writer's whole stream. */
export interface DataFlowSyncHold {
  table: string | null;
  reason: string;
  since: string;
}

/** A `ships` edge's org relay, read from the platform DB (never the store). */
export interface DataFlowShipsSync {
  state: DataFlowSyncState;
  /** The org's `min_interval_secs`; null for the relay's own near-real-time cadence. */
  intervalSecs: number | null;
  /** When the newest pass that left nothing waiting began. */
  lastPassAt: string | null;
  /** Since when changes have waited; null when nothing waits. */
  pendingSince: string | null;
  failures: number;
  retryAfter: string | null;
  holds: DataFlowSyncHold[];
}

export interface DataFlowNode {
  /** Stable: `pipe:<ws>:<name>`, `schema:<ws>[:<database>]:<schema>`, `app:<id>`,
   *  `fn:<app>:<name>`, … */
  id: string;
  type: DataFlowNodeType;
  label: string;
  /** A function's app. */
  parent?: string;
  /** Free-form facts: `workspace`, `plane` (`warehouse` | `oltp`), `source_kind`,
   *  `missing`, `ambiguous`, `invalid`, `customer_warehouse`, `environment`,
   *  `object` (`changes` | `view`: a table the change stream ships into, or the
   *  current-state view over it), … */
  meta: Record<string, unknown>;
}

export interface DataFlowEdge {
  from: string;
  to: string;
  kind: DataFlowEdgeKind;
  /** Always true until observed edges ship. */
  declared: boolean;
  /** What declared it: `airway`, `airhouseMigrations`, `migrations`, `oltpChanges`,
   *  `destinations`, `airhouse`, `oltp`, `on`, `oxygen.sourceUploads`, `calls`, `events`. */
  via: string[];
  tables?: string[];
  /** A `ships` edge's columns left in the store (`oltpChanges.tables.<t>.exclude`),
   *  as `<table>.<column>`: they reach neither the change log nor Airhouse. */
  excluded?: string[];
  /** The functions folded into the `from` app: a `publishes` edge's publishers. */
  from_functions?: string[];
  /** The functions folded into the `to` app: a `publishes` edge's subscribers,
   *  a `calls` edge's functions called. */
  to_functions?: string[];
  /** An upload into a pipeline: whether an org admin approved it. */
  approved?: boolean;
  /** The event types a `publishes` edge carries. */
  events?: string[];
  /** Absent for an edge the platform would run. */
  problems?: DataFlowEdgeProblem[];
  /** On a `ships` edge: how its org's relay is shipping it. */
  sync?: DataFlowShipsSync;
}

export interface DataFlow {
  generated_at: string;
  org: { id: string; name: string; slug: string };
  workspaces: { id: string; name: string }[];
  truncated: boolean;
  level: DataFlowLevel;
  nodes: DataFlowNode[];
  edges: DataFlowEdge[];
}

export interface DataFlowQuery {
  org_id: string;
  workspace_id?: string;
  focus?: string;
  depth?: number;
  level?: DataFlowLevel;
}
