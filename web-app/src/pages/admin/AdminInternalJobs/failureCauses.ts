import type { FailureGroup, QueueRow } from "@/services/api/internalJobs";
import { groupTone } from "./failureGroups";

/**
 * The failure browser's derived state: causes, then the jobs one cause took down.
 *
 * **A cause is a signature across workspaces.** The server groups failures by task type,
 * workspace and signature, so one platform fault that reaches every workspace arrives as
 * one group per workspace. On dev that was seven rows of `27 of 30 rollups failed`, one
 * per tenant, which read as seven incidents. Merging on the signature states the failure
 * once and lists what it reached underneath, the `groupByCause` rule
 * (`AdminWorkspaceHealth/`).
 */

/**
 * The server's signature, in TypeScript: what changes between occurrences of one fault is
 * masked, so they group. It must mask exactly as `SIGNATURE_MASKS` in
 * `crates/access/api/src/internal_jobs_failure_groups.rs` does, or no job would match its
 * cause; both are checked against `failureSignatures.fixtures.json`, the one list of cases.
 *
 * In order, each pass seeing the previous one's output:
 * 1. a UUID becomes `…` (first: it holds digits);
 * 2. a prefixed random id (`eph_3e9QsHyNSSMX`, `oxy_<32 hex>`) keeps its prefix: `eph_…`.
 *    The suffix must hold an upper-case letter or a digit, so `app_people_rw` stays;
 * 3. a quoted token without spaces (`"acme"`, `'sales'`) becomes `"…"` / `'…'`: the same
 *    refusal on two tenants is one fault. Quoted prose keeps its words;
 * 4. a run of 8+ letters and digits holding both (a hash, a base62 id) becomes `…`;
 * 5. every remaining run of digits becomes `#`.
 *
 * Prod split one expired-credential fault 60 ways on the credential's random name before
 * passes 2–4 existed. Only constructs both engines read the same way are used: `\b` here
 * is `\m`/`\M` there, and lookahead is supported by both.
 */
export const SIGNATURE_MASKS: ReadonlyArray<readonly [RegExp, string]> = [
  [/[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}/g, "…"],
  [/\b([a-z]{2,8})_(?=[A-Za-z0-9]*[A-Z0-9])[A-Za-z0-9]{8,}\b/g, "$1_…"],
  [/"[^" \t\r\n]{1,128}"/g, '"…"'],
  [/'[^' \t\r\n]{1,128}'/g, "'…'"],
  [/\b(?=[A-Za-z0-9]*[0-9])(?=[A-Za-z0-9]*[A-Za-z])[A-Za-z0-9]{8,}\b/g, "…"],
  [/[0-9]+/g, "#"]
];

export function maskError(message: string | null | undefined): string {
  return SIGNATURE_MASKS.reduce(
    (text, [pattern, replacement]) => text.replace(pattern, replacement),
    message ?? ""
  );
}

/**
 * A short, stable id for a cause, for the URL and for testids: FNV-1a over the task type
 * and signature. A signature can run to kilobytes, which is no way to share a link.
 */
export function causeId(taskType: string, signature: string): string {
  let hash = 0x811c9dc5;
  for (const ch of `${taskType}\u0000${signature}`) {
    hash ^= ch.codePointAt(0) ?? 0;
    hash = Math.imul(hash, 0x01000193) >>> 0;
  }
  return hash.toString(36);
}

export interface FailureCause {
  id: string;
  taskType: string;
  signature: string;
  /** The most recent real error, unmasked: what the operator reads. */
  error: string | null;
  occurrences: number;
  dead: number;
  firstSeen: string;
  lastSeen: string;
  /** One per workspace the cause reached, most occurrences first. */
  groups: FailureGroup[];
}

const later = (a: string, b: string) => (new Date(a) > new Date(b) ? a : b);
const earlier = (a: string, b: string) => (new Date(a) < new Date(b) ? a : b);

/**
 * Merge per-workspace groups into causes, most occurrences first (ties: most recent).
 * The error shown is the one from the group that fired last, so it is current.
 */
export function causesFrom(groups: readonly FailureGroup[]): FailureCause[] {
  const byId = new Map<string, FailureCause>();
  for (const g of groups) {
    const id = causeId(g.task_type, g.signature);
    const cause = byId.get(id);
    if (!cause) {
      byId.set(id, {
        id,
        taskType: g.task_type,
        signature: g.signature,
        error: g.latest_error,
        occurrences: g.occurrences,
        dead: g.dead,
        firstSeen: g.first_seen,
        lastSeen: g.last_seen,
        groups: [g]
      });
      continue;
    }
    if (new Date(g.last_seen) > new Date(cause.lastSeen)) cause.error = g.latest_error;
    cause.occurrences += g.occurrences;
    cause.dead += g.dead;
    cause.firstSeen = earlier(cause.firstSeen, g.first_seen);
    cause.lastSeen = later(cause.lastSeen, g.last_seen);
    cause.groups.push(g);
  }
  const causes = [...byId.values()];
  for (const c of causes) c.groups.sort((a, b) => b.occurrences - a.occurrences);
  return causes.sort(
    (a, b) =>
      b.occurrences - a.occurrences ||
      new Date(b.lastSeen).getTime() - new Date(a.lastSeen).getTime()
  );
}

/**
 * The Causes tier: grouped under their task type, the type with the most failures first,
 * and inside a type the cause with the most failures first.
 *
 * **Worst-first, unlike the OLTP and compile browsers' alphabetical tiers.** Those list
 * names, which type-ahead finds; these list error messages, which nobody types. What
 * this column is for is "what is breaking most", and count order answers it.
 */
export function causesInOrder(causes: readonly FailureCause[]): FailureCause[] {
  const typeTotal = new Map<string, number>();
  for (const c of causes)
    typeTotal.set(c.taskType, (typeTotal.get(c.taskType) ?? 0) + c.occurrences);
  return [...causes].sort(
    (a, b) =>
      (typeTotal.get(b.taskType) ?? 0) - (typeTotal.get(a.taskType) ?? 0) ||
      a.taskType.localeCompare(b.taskType) ||
      b.occurrences - a.occurrences
  );
}

/** Danger when a job died or the cause fired in the last day; warn once it went quiet. */
export function causeTone(cause: FailureCause, now = Date.now()): "danger" | "warn" {
  return groupTone({ ...cause.groups[0], dead: cause.dead, last_seen: cause.lastSeen }, now);
}

/** A cause's one-line name: the first line of its current error. */
export function causeLabel(cause: FailureCause): string {
  const text = cause.error ?? cause.signature;
  return text.split("\n")[0].trim() || "No error recorded on the run";
}

/**
 * The jobs a cause took down, out of the recent failures the page already holds: same
 * task type, same masked error. This replaces "Show jobs", which put the workspace name in
 * the console's free-text search and so showed that workspace's *other* failures too.
 */
export function jobsForCause(rows: readonly QueueRow[], cause: FailureCause): QueueRow[] {
  return rows.filter(
    (r) => r.task_type === cause.taskType && maskError(r.run_error_message) === cause.signature
  );
}

export interface CausesSummary {
  causes: number;
  failures: number;
  workspaces: number;
  dead: number;
}

export function causesSummary(causes: readonly FailureCause[]): CausesSummary {
  const workspaces = new Set<string>();
  // A job with no workspace (a platform task) is not a workspace hit.
  for (const c of causes)
    for (const g of c.groups) if (g.workspace_id) workspaces.add(g.workspace_id);
  return {
    causes: causes.length,
    failures: causes.reduce((n, c) => n + c.occurrences, 0),
    workspaces: workspaces.size,
    dead: causes.reduce((n, c) => n + c.dead, 0)
  };
}

/**
 * `3 causes behind 1,214 failures in 5 workspaces, last 7 days.` Counts causes, not the
 * server's per-workspace groups: the sentence this replaced said "87 causes" on dev, of
 * which 69 were distinct.
 */
export function causesSentence(s: CausesSummary, days: number): string {
  if (s.causes === 0) return `Nothing has failed in the last ${days} days.`;
  const causes = s.causes === 1 ? "1 cause" : `${s.causes} causes`;
  const failures =
    s.failures === 1 ? "1 failure" : `${s.failures.toLocaleString("en-US")} failures`;
  const where = s.workspaces === 1 ? "1 workspace" : `${s.workspaces} workspaces`;
  return `${causes} behind ${failures} in ${where}, last ${days} days.`;
}

/** What the URL says is selected. Other params (the console's `?q=`) are carried. */
export interface CauseLocation {
  cause: string | null;
  job: string | null;
}

export function causesHref(pathname: string, current: URLSearchParams, loc: CauseLocation): string {
  const params = new URLSearchParams(current);
  params.delete("cause");
  params.delete("job");
  if (loc.cause) params.set("cause", loc.cause);
  if (loc.cause && loc.job) params.set("job", loc.job);
  const qs = params.toString();
  return qs ? `${pathname}?${qs}` : pathname;
}

export interface CausePathSegment {
  label: string;
  to?: string;
}

const clip = (text: string, max: number) =>
  text.length > max ? `${text.slice(0, max - 1)}…` : text;

/** The path bar: All causes › the cause › the job, the last one not a link. */
export function causesPath(
  pathname: string,
  current: URLSearchParams,
  cause: FailureCause | null,
  job: QueueRow | null
): CausePathSegment[] {
  const segments: CausePathSegment[] = [{ label: "All causes" }];
  if (!cause) return segments;
  segments[0].to = causesHref(pathname, current, { cause: null, job: null });
  segments.push({ label: clip(causeLabel(cause), 48) });
  if (!job) return segments;
  segments[1].to = causesHref(pathname, current, { cause: cause.id, job: null });
  segments.push({ label: `${job.workspace_name ?? "No workspace"} · ${job.task_id.slice(-8)}` });
  return segments;
}
