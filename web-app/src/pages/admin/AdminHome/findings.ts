import ROUTES from "@/libs/utils/routes";
import {
  fleetSummary as airhouseSummary,
  isProvisioned as isAirhouseProvisioned
} from "@/pages/admin/AdminAirhouse/airhouseBrowserModel";
import { credentialAge, STALE_AFTER_DAYS } from "@/pages/admin/AdminAirhouse/credentialAge";
import { compileState } from "@/pages/admin/AdminCompiles/compileState";
import { lifecycleVerdict } from "@/pages/admin/AdminCustomApps/appStatus";
import {
  isProvisioned as isOltpProvisioned,
  needsAttention as oltpNeedsAttention,
  tenantProblem
} from "@/pages/admin/AdminOltp/oltpBrowserModel";
import {
  groupByCause,
  groupStale,
  type HealthCause
} from "@/pages/admin/AdminWorkspaceHealth/groupByCause";
import type { AdminTone } from "@/pages/admin/components/adminTone";
import { fleetLiveness } from "@/pages/admin/components/workerLiveness";
import {
  classifyHealth,
  countByClass,
  HEALTH_CLASS,
  STALE_WHY_SHORT,
  shortDate
} from "@/pages/admin/components/workspaceHealthTone";
import type {
  AdminOrgMeta,
  AdminUserRow,
  AdminUsersPage,
  AdminWorkspaceRow
} from "@/services/api/adminTenants";
import type { AirhouseFleet } from "@/services/api/airhouseAdmin";
import type { WorkspaceCompileRow } from "@/services/api/compiles";
import type { QueueStatsResponse, WorkersResponse } from "@/services/api/internalJobs";
import type { OltpTenantRow } from "@/services/api/oltp";
import type { WorkspaceHealthEntry, WorkspaceHealthResponse } from "@/services/api/workspaceHealth";
import type { FleetHealthResponse } from "@/types/apps";

/**
 * The console's landing page asks one question — *does anything need me?* — and these
 * functions answer it, one signal source at a time.
 *
 * Each returns a report: the findings worth waking someone for, and the sentence to show
 * when there are none. Keeping them pure and separate from the page is what lets the
 * ranking be tested against real fleet shapes instead of eyeballed in a browser; the
 * thresholds below are the ones the detail pages already use, imported rather than
 * restated.
 */
export type Finding = {
  /** Stable across renders and unique within a report — React key and `data-testid`. */
  id: string;
  tone: Extract<AdminTone, "danger" | "warn">;
  /** The headline, with the number in it: "9 workspaces unhealthy". */
  title: string;
  /** The qualifier that decides whether to click: "from 1 distinct cause". */
  detail: string;
  /** Where to go to act on it. */
  to: string;
};

/**
 * What a report is given: the query, not its data. Passing `data` alone made a failed
 * fetch indistinguishable from a healthy fleet — every report fell through to its "all
 * clear" sentence and the home rendered it under a green tick, on the one page whose job
 * is to answer *does anything need me?*. Caught in review of #3256.
 */
export type SourceInput<T> = { data: T | undefined; isError?: boolean };

export type SourceReport = {
  key: string;
  label: string;
  to: string;
  findings: Finding[];
  /** What to say when `findings` is empty. Never "OK" alone — say what was checked. */
  ok: string;
  /**
   * Whether `ok` is a clean bill of health, a caveat, or no answer at all.
   *
   * - `muted` — nothing is down, but nothing was measured either ("capture is not
   *   configured"); a tick would claim a verdict nobody took.
   * - `unknown` — the source itself failed to load. Never a tick: a control plane that
   *   is down must not read as a control plane with nothing to report.
   */
  okTone?: "ok" | "muted" | "unknown";
};

const plural = (n: number, one: string, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;

/** The shared "this source did not answer" outcome. */
const unanswered = (base: Omit<SourceReport, "findings">, what: string): SourceReport => ({
  ...base,
  findings: [],
  ok: `Couldn't check ${what}.`,
  okTone: "unknown"
});

/**
 * "Checked 3h ago": how old the evidence behind an all-clear is. `at` is the *oldest*
 * of the checks it stands for, so the line never sounds fresher than its weakest part.
 */
export function evidenceAge(at: string | null | undefined, now = Date.now()): string | null {
  const a = ago(at, now);
  return a ? `checked ${a}` : null;
}

/** "3h ago", coarse on purpose: a home line, not a log. */
export function ago(at: string | null | undefined, now = Date.now()): string | null {
  if (!at) return null;
  const mins = Math.max(0, Math.round((now - new Date(at).getTime()) / 60_000));
  if (mins < 1) return "just now";
  if (mins < 60) return `${mins}m ago`;
  const hours = Math.round(mins / 60);
  if (hours < 48) return `${hours}h ago`;
  return `${Math.round(hours / 24)}d ago`;
}

/** The earliest of some timestamps, or `null` when there are none. */
function oldest(stamps: Array<string | null | undefined>): string | null {
  return extreme(stamps, (a, b) => a < b);
}

/** The latest of some timestamps, or `null` when there are none. */
function newest(stamps: Array<string | null | undefined>): string | null {
  return extreme(stamps, (a, b) => a > b);
}

function extreme(
  stamps: Array<string | null | undefined>,
  wins: (a: number, b: number) => boolean
): string | null {
  let best: string | null = null;
  for (const at of stamps) {
    if (at && (best === null || wins(new Date(at).getTime(), new Date(best).getTime()))) best = at;
  }
  return best;
}

/** "oldest Jul 27 — 1 scheduled, not evaluated, 9 checks off in config.yml". */
function staleDetail(stale: HealthCause[], now: number): string {
  const since = oldest(stale.flatMap((c) => c.workspaces.map((w) => w.checked_at)));
  const parts = stale.map(
    (c) => `${c.workspaces.length} ${c.stale ? STALE_WHY_SHORT[c.stale] : ""}`
  );
  return `${since ? `oldest ${shortDate(since, now)} — ` : ""}${parts.join(", ")}`;
}

export function healthReport(
  query: SourceInput<WorkspaceHealthResponse>,
  now = Date.now()
): SourceReport {
  const base = {
    key: "health",
    label: "Workspace health",
    to: ROUTES.ADMIN.WORKSPACE_HEALTH,
    ok: "No workspace is failing its health checks."
  };
  if (query.isError || !query.data) return unanswered(base, "workspace health");
  const data = query.data;

  // A verdict nobody has refreshed in three check intervals is not evidence: on prod ten
  // "healthy" rows were last written in July and August, and the home called the fleet
  // healthy on their word. Stale workspaces are their own finding, never part of the
  // all-clear, and never counted among the failing (their failure, if any, is history).
  // A workspace that switched checks off in its config.yml is absent, not stale: it is
  // the tenant's choice and nobody here can act on it, so it is named in the all-clear
  // and never raised as a finding.
  const { current, stale: allStale } = groupStale(data.workspaces, now);
  const stale = allStale.filter((c) => c.stale && HEALTH_CLASS[c.stale].attention);
  const n = countByClass(data.workspaces, now);
  const staleCount = n.not_running + n.unscheduled;
  const failing = current.filter((w) => classifyHealth(w, now) === "failing");
  const findings: Finding[] = [];

  if (failing.length > 0) {
    const causes = groupByCause(failing);
    const unhealthy = failing.filter((w) => w.status === "unhealthy").length;
    findings.push({
      id: "health-attention",
      tone: unhealthy > 0 ? "danger" : "warn",
      title: `${plural(failing.length, "workspace")} need${failing.length === 1 ? "s" : ""} attention`,
      // The number that changes what you do: one cause is one fix, nine is an outage.
      detail: `from ${plural(causes.length, "distinct cause")}`,
      to: ROUTES.ADMIN.WORKSPACE_HEALTH
    });
  }
  if (staleCount > 0) {
    findings.push({
      id: "health-stale",
      tone: "warn",
      title: `${plural(staleCount, "workspace")} not checked recently`,
      // One line per reason, worst first: "scheduled, but not evaluated" is the
      // platform's problem; "health checks are off" is a config.yml the tenant changed.
      detail: staleDetail(stale, now),
      to: `${ROUTES.ADMIN.WORKSPACE_HEALTH}?view=workspaces`
    });
  }
  if (findings.length > 0) return { ...base, findings };

  return { ...base, findings: [], ok: healthAllClear(current, n.opted_out, now) };
}

/**
 * The all-clear: every workspace checked is healthy, how old the oldest check is, and how
 * many opted out. With nothing checked it says so, never "All 0 workspaces healthy" — a
 * claim of health over an empty set.
 */
function healthAllClear(current: WorkspaceHealthEntry[], optedOut: number, now: number): string {
  const tail = optedOut > 0 ? ` · ${optedOut} opted out` : "";
  if (current.length === 0) return `No workspace is being checked${tail}.`;
  const age = evidenceAge(oldest(current.map((w) => w.checked_at)), now);
  return `All ${plural(current.length, "workspace")} healthy${age ? ` · ${age}` : ""}${tail}.`;
}

export function jobsReport(
  statsQuery: SourceInput<QueueStatsResponse>,
  workersQuery: SourceInput<WorkersResponse>,
  now = Date.now()
): SourceReport {
  const base = {
    key: "jobs",
    label: "Internal jobs",
    to: ROUTES.ADMIN.INTERNAL_JOBS,
    ok: "Queue is clear and every worker is answering."
  };
  // Either half failing means the queue's state is unknown: a clear queue with an
  // unreachable worker list is not "every worker is answering".
  if (statsQuery.isError || workersQuery.isError || (!statsQuery.data && !workersQuery.data)) {
    return unanswered(base, "the job queue");
  }
  const stats = statsQuery.data;
  const workers = workersQuery.data;
  const findings: Finding[] = [];

  if (stats) {
    // The 24h window, not `total`: a job that died last month is history, not an alert.
    const { dead, failed } = stats.last_24h;
    if (dead > 0) {
      findings.push({
        id: "jobs-dead",
        tone: "danger",
        title: `${plural(dead, "dead job")} in 24h`,
        detail: "exhausted every retry — re-enqueue or discard",
        to: ROUTES.ADMIN.INTERNAL_JOBS
      });
    }
    if (failed > 0) {
      findings.push({
        id: "jobs-failed",
        tone: "warn",
        title: `${plural(failed, "failed job")} in 24h`,
        detail: "retryable, but check the failure is not systematic",
        to: ROUTES.ADMIN.INTERNAL_JOBS
      });
    }
  }

  // `supported: false` means the deployment's schema predates the column — that is a
  // missing capability, not a broken fleet, so it must not read as an alert.
  if (!workers?.supported) return { ...base, findings };
  const fleet = workerFindings(workers, now);
  return {
    ...base,
    findings: [...findings, ...fleet.findings],
    ok: fleet.size > 0 ? fleet.ok : base.ok
  };
}

/**
 * The worker half of the jobs source. Retired workers — earlier rollouts' pods, still
 * listed — are left out of both the finding and its denominator: "9 stale of 12" was nine
 * old pods and a healthy fleet.
 */
function workerFindings(
  workers: WorkersResponse,
  now: number
): { findings: Finding[]; size: number; ok: string } {
  const liveness = fleetLiveness(workers.workers, now);
  const retired = [...liveness.values()].filter((l) => l === "retired").length;
  const size = workers.workers.length - retired;
  const stale = workers.workers.filter((w) => liveness.get(w.worker_id) === "stale").length;
  const findings: Finding[] =
    stale === 0
      ? []
      : [
          {
            id: "jobs-stale-workers",
            tone: "danger",
            title: `${plural(stale, "worker")} stale`,
            detail:
              stale === size
                ? "the whole fleet has stopped claiming"
                : `of ${size} in the current fleet`,
            to: ROUTES.ADMIN.INTERNAL_JOBS
          }
        ];
  const lastClaim = newest(workers.workers.map((w) => w.last_claim_at));
  const parts = [
    `Queue clear; ${plural(size, "worker")} answering`,
    retired > 0 ? ` (${retired} retired)` : "",
    lastClaim ? ` · last claim ${ago(lastClaim, now)}` : ""
  ];
  return { findings, size, ok: `${parts.join("")}.` };
}

export function compilesReport(
  query: SourceInput<{ rows: WorkspaceCompileRow[] }>,
  /** What the page asked for. A full page may be a truncated fleet — say so. */
  limit?: number
): SourceReport {
  const base = {
    key: "compiles",
    label: "Compile revisions",
    to: ROUTES.ADMIN.COMPILES,
    ok: "Every workspace is compiled and serving its latest revision."
  };
  if (query.isError || !query.data) return unanswered(base, "compile revisions");
  const rows = query.data.rows;

  const findings: Finding[] = [];
  const notReady = rows.filter((r) => r.current_status !== "ready");
  // Serving, but every compile since its last good one failed. It answers today and
  // will keep answering yesterday's model until someone fixes it — the state that read
  // "ready · up to date" for 18 days on dev. Same rule as the compiles page's State.
  const failing = rows.filter((r) => r.current_status === "ready" && compileState(r) === "failing");
  const behind = rows.filter((r) => r.current_status === "ready" && compileState(r) === "behind");

  if (notReady.length > 0) {
    findings.push({
      id: "compiles-not-ready",
      tone: "danger",
      title: `${plural(notReady.length, "workspace")} not serving`,
      // This is the 503 `needs_recompile` an operator gets paged about.
      detail: "no promoted revision — these answer 503",
      to: ROUTES.ADMIN.COMPILES
    });
  }
  if (failing.length > 0) {
    findings.push({
      id: "compiles-failing",
      tone: "danger",
      title: `${plural(failing.length, "workspace")} failing to compile`,
      detail: "serving an older revision; every compile since has failed",
      to: ROUTES.ADMIN.COMPILES
    });
  }
  if (behind.length > 0) {
    findings.push({
      id: "compiles-behind",
      tone: "warn",
      title: `${plural(behind.length, "workspace")} behind`,
      detail: "serving an older revision than the latest ready one",
      to: ROUTES.ADMIN.COMPILES
    });
  }
  // `rows.length === limit` means the page was full, so there may be more behind it —
  // "All 200 workspaces compiled" would be a claim about a fleet this never saw.
  const truncated = limit !== undefined && rows.length >= limit;
  return {
    ...base,
    findings,
    ok: truncated
      ? `The ${plural(rows.length, "workspace")} checked are compiled and up to date.`
      : `All ${plural(rows.length, "workspace")} compiled and up to date.`
  };
}

export function appsReport(query: SourceInput<FleetHealthResponse>): SourceReport {
  const base = {
    key: "apps",
    label: "Custom apps",
    to: ROUTES.ADMIN.CUSTOMER_APPS,
    ok: "Every published app is serving."
  };
  if (query.isError || !query.data) return unanswered(base, "custom-app health");
  const data = query.data;

  const findings: Finding[] = [];
  // Through the one verdict mapping every app surface reads (`lifecycleVerdict`), so a
  // row the console calls "Down" is the row this page counts as down. The fleet endpoint
  // lists only published apps, hence `published: true` for every row.
  const verdicts = data.apps.map((a) => ({
    row: a,
    verdict: lifecycleVerdict({ published: true, health: a.health })
  }));
  const down = verdicts.filter((v) => v.verdict.status === "down").map((v) => v.row);
  const degraded = verdicts.filter((v) => v.verdict.status === "degraded").map((v) => v.row);

  if (down.length > 0) {
    findings.push({
      id: "apps-down",
      tone: "danger",
      title: `${plural(down.length, "app")} down`,
      detail: down[0].reason ?? "check the app's build and manifest",
      to: ROUTES.ADMIN.CUSTOMER_APPS
    });
  }
  if (degraded.length > 0) {
    findings.push({
      id: "apps-degraded",
      tone: "warn",
      title: `${plural(degraded.length, "app")} degraded`,
      detail: degraded[0].reason ?? "elevated failures against its own baseline",
      to: ROUTES.ADMIN.CUSTOMER_APPS
    });
  }

  // Capture being off is a *console* gap, not an app outage: every app then reads
  // "unmeasured", which is exactly the state that must not be mistaken for healthy.
  if (!data.observability_configured) {
    return {
      ...base,
      findings,
      ok: "No app is being measured — observability capture is not configured.",
      okTone: "muted"
    };
  }
  // `quiet` (no traffic) and `not_measured` are deliberately not findings: neither is an
  // outage, and treating "nobody visited" as a problem is how a console teaches its
  // operators to ignore it.
  return { ...base, findings, ok: `All ${plural(data.apps.length, "published app")} serving.` };
}

/**
 * The org OLTP fleet: the same rule as the OLTP page's own "need attention" number
 * (`needsAttention` in its browser model), so the two can never disagree. Drift is split
 * out from the rest because it is the common case and a different fix: a platform schema
 * behind but still serving, where `failed` and "no analyst" serve nothing.
 */
export function oltpReport(query: SourceInput<OltpTenantRow[]>): SourceReport {
  const base = {
    key: "oltp",
    label: "OLTP",
    to: ROUTES.ADMIN.OLTP,
    ok: "Every org database is serving its current schema."
  };
  if (query.isError || !query.data) return unanswered(base, "the OLTP fleet");
  const provisioned = query.data.filter(isOltpProvisioned);
  const attention = provisioned.filter(oltpNeedsAttention);
  const findings: Finding[] = [];

  const broken = attention.filter((r) => tenantProblem(r)?.tone === "danger");
  const drift = attention.filter((r) => tenantProblem(r)?.label === "drift");
  const other = attention.filter((r) => !broken.includes(r) && !drift.includes(r));
  if (broken.length > 0) {
    findings.push({
      id: "oltp-broken",
      tone: "danger",
      title: `${plural(broken.length, "org database")} not serving`,
      detail: summarize(broken.map((r) => `${r.org_name} (${tenantProblem(r)?.label})`)),
      to: ROUTES.ADMIN.OLTP
    });
  }
  if (drift.length > 0) {
    findings.push({
      id: "oltp-drift",
      tone: "warn",
      title: `${plural(drift.length, "org database")} with schema drift`,
      detail: `platform schema behind — ${summarize(drift.map((r) => r.org_name))}`,
      to: ROUTES.ADMIN.OLTP
    });
  }
  if (other.length > 0) {
    findings.push({
      id: "oltp-other",
      tone: "warn",
      title: `${plural(other.length, "org database")} not active`,
      detail: summarize(other.map((r) => `${r.org_name} (${tenantProblem(r)?.label})`)),
      to: ROUTES.ADMIN.OLTP
    });
  }
  return { ...base, findings, ok: `All ${plural(provisioned.length, "org database")} serving.` };
}

/**
 * The Airhouse fleet: a warehouse that cannot serve (the page's `fleetSummary`), and a
 * service-account key past its rotation age (`credentialAge`, 90 days). The key is the
 * quiet one: it works until the day it is revoked, and the page drew it in amber — "never
 * rotated · 199d" — where nobody looking at the home would see it.
 */
export function airhouseReport(query: SourceInput<AirhouseFleet>, now = Date.now()): SourceReport {
  const base = {
    key: "airhouse",
    label: "Airhouse",
    to: ROUTES.ADMIN.AIRHOUSE,
    ok: "Every warehouse is serving and its key is in date."
  };
  if (query.isError || !query.data) return unanswered(base, "the Airhouse fleet");
  const rows = query.data.rows;
  const summary = airhouseSummary(rows);
  const findings: Finding[] = [];

  if (summary.attention > 0) {
    findings.push({
      id: "airhouse-attention",
      tone: summary.broken > 0 ? "danger" : "warn",
      title: `${plural(summary.attention, "warehouse")} cannot serve`,
      detail: [
        summary.broken > 0 ? `${summary.broken} with no service account` : null,
        summary.degraded > 0 ? `${summary.degraded} not active` : null
      ]
        .filter(Boolean)
        .join(", "),
      to: ROUTES.ADMIN.AIRHOUSE
    });
  }
  const overdue = rows.filter((r) => isAirhouseProvisioned(r) && credentialAge(r, now).overdue);
  if (overdue.length > 0) {
    const never = overdue.filter((r) => !r.sa_rotated_at).length;
    findings.push({
      id: "airhouse-keys",
      tone: "warn",
      title: `${plural(overdue.length, "Airhouse key")} ${never === overdue.length ? "never rotated" : "overdue for rotation"}`,
      detail: `${STALE_AFTER_DAYS}+ days old — ${summarize(overdue.map((r) => r.org_name))}`,
      to: ROUTES.ADMIN.AIRHOUSE
    });
  }
  // A truncated provisioned half is a prefix: say the all-clear covers what was read.
  const ok = query.data.truncated.provisioned
    ? `The ${plural(summary.provisioned, "warehouse")} read: all serving, keys in date.`
    : `All ${plural(summary.provisioned, "warehouse")} serving, keys in date.`;
  return { ...base, findings, ok };
}

/** "Acme, Globex and 3 more". */
function summarize(names: string[], show = 2): string {
  const unique = [...new Set(names)];
  if (unique.length <= show) return unique.join(", ");
  return `${unique.slice(0, show).join(", ")} and ${unique.length - show} more`;
}

/** The three tenant directories the tenants source reads, each optional by grant. */
export type TenantInputs = {
  orgs?: SourceInput<AdminOrgMeta[]>;
  users?: SourceInput<AdminUserRow[]>;
  workspaces?: SourceInput<AdminWorkspaceRow[]>;
  /**
   * `GET /admin/users?filter=no-org&page_size=1`: the server's own count of active,
   * non-service-account users in no org, the list the finding links to. When it answers
   * with a total, the finding is exact; otherwise (still loading, failed, or a server
   * without `x-total-count`) it falls back to counting the directory page.
   */
  orglessTotal?: SourceInput<AdminUsersPage>;
  /**
   * The page size each directory was read with. The lists carry no total, so a full
   * page is a fleet this never saw the end of: its counts read "200+", not "200".
   */
  pageSize?: number;
};

/** "94 users", or "94+ users" when it was counted on a page that came back full. */
function counted(n: number, one: string, more: boolean): string {
  return `${n}${more ? "+" : ""} ${n === 1 && !more ? one : `${one}s`}`;
}

const DAY_MS = 24 * 60 * 60 * 1000;

/** No members and older than `days`: an org somebody created and nobody joined. */
export function findStaleOrgs(orgs: AdminOrgMeta[], days = 90, now = Date.now()): AdminOrgMeta[] {
  return orgs.filter(
    (o) =>
      o.member_count === 0 &&
      (!o.created_at || now - new Date(o.created_at).getTime() > days * DAY_MS)
  );
}

/**
 * Active users who belong to no org — signed up, and landed nowhere. Service accounts
 * are org-owned and in no org by membership on purpose, and the Users list this finding
 * links to (`filter=no-org`) leaves them out; counting them made Home's number larger
 * than the list it opened (prod: 94 here, 91 there).
 */
function findOrglessUsers(users: AdminUserRow[]): AdminUserRow[] {
  return users.filter((u) => u.org_count === 0 && u.status === "active" && !u.is_service_account);
}

/**
 * Tenant-side triage: what the Operator overview page reported, as one source of the
 * home. That page was a second "does anything need me" beside this one, reached only from
 * a link at the bottom of it; two pages answering one question is how one of them stops
 * being read.
 *
 * Each directory is read only when the grant reaches it (the caller passes `undefined`
 * otherwise), and a directory that did not answer makes the whole source unanswered
 * rather than quietly reporting the others as all clear.
 */
export function tenantsReport({
  orgs,
  users,
  workspaces,
  orglessTotal,
  pageSize
}: TenantInputs): SourceReport {
  const base = {
    key: "tenants",
    label: "Tenants",
    to: ROUTES.ADMIN.TENANTS_OF("orgs"),
    ok: "No stale orgs, stranded users or broken workspaces."
  };
  const inputs: SourceInput<unknown[]>[] = [];
  for (const q of [orgs, users, workspaces]) if (q) inputs.push(q);
  if (inputs.length === 0 || inputs.some((q) => q.isError || !q.data)) {
    return unanswered(base, "the tenant directories");
  }

  const findings: Finding[] = [
    ...(workspaces?.data ? workspaceFindings(workspaces.data) : []),
    ...(users?.data
      ? orglessFindings(users.data, pageWasFull(users.data, pageSize), exactTotal(orglessTotal))
      : []),
    ...(orgs?.data ? staleOrgFindings(orgs.data) : [])
  ];
  const totals = [
    orgs?.data ? counted(orgs.data.length, "org", pageWasFull(orgs.data, pageSize)) : null,
    users?.data ? counted(users.data.length, "user", pageWasFull(users.data, pageSize)) : null,
    workspaces?.data
      ? counted(workspaces.data.length, "workspace", pageWasFull(workspaces.data, pageSize))
      : null
  ].filter(Boolean);
  return { ...base, findings, ok: `${totals.join(", ")} — nothing stranded.` };
}

/** Whether a directory page came back full: its counts are then a floor, not a total. */
function pageWasFull(rows: unknown[], pageSize: number | undefined): boolean {
  return pageSize !== undefined && rows.length >= pageSize;
}

/** "Acme", or "Acme and 3 more". */
function firstAndMore(names: string[]): string {
  return names.length === 1 ? names[0] : `${names[0]} and ${names.length - 1} more`;
}

function workspaceFindings(rows: AdminWorkspaceRow[]): Finding[] {
  const findings: Finding[] = [];
  const failed = rows.filter((w) => w.status === "failed");
  if (failed.length > 0) {
    findings.push({
      id: "tenants-failed-workspaces",
      tone: "danger",
      title: `${plural(failed.length, "workspace")} failed to provision`,
      detail: firstAndMore(failed.map((w) => w.name)),
      to: `${ROUTES.ADMIN.WORKSPACES}?status=failed`
    });
  }
  const orphan = rows.filter((w) => w.org_id === null);
  if (orphan.length > 0) {
    findings.push({
      id: "tenants-orphan-workspaces",
      tone: "warn",
      title: `${plural(orphan.length, "workspace")} with no org`,
      detail: "nobody can reach them through an org's console",
      to: ROUTES.ADMIN.WORKSPACES
    });
  }
  return findings;
}

/** The server's total, when it gave one; `null` sends the caller back to counting a page. */
function exactTotal(q: SourceInput<AdminUsersPage> | undefined): number | null {
  return q && !q.isError ? (q.data?.total ?? null) : null;
}

function orglessFindings(rows: AdminUserRow[], pageFull: boolean, total: number | null): Finding[] {
  const n = total ?? findOrglessUsers(rows).length;
  if (n === 0) return [];
  return [
    {
      id: "tenants-orgless-users",
      tone: "warn",
      // The server's total is exact. Without it, a count from one page of users is a
      // floor once that page came back full: "91+".
      title: `${counted(n, "active user", total === null && pageFull)} in no org`,
      detail: "signed up and landed nowhere",
      // Straight to the users the finding is about, not the whole directory.
      to: `${ROUTES.ADMIN.TENANTS_OF("users")}&filter=no-org`
    }
  ];
}

function staleOrgFindings(rows: AdminOrgMeta[]): Finding[] {
  const stale = findStaleOrgs(rows);
  if (stale.length === 0) return [];
  return [
    {
      id: "tenants-stale-orgs",
      tone: "warn",
      title: `${plural(stale.length, "org")} with no members after 90 days`,
      detail: firstAndMore(stale.map((o) => o.name)),
      to: ROUTES.ADMIN.TENANTS_OF("orgs")
    }
  ];
}

const TONE_RANK: Record<Finding["tone"], number> = { danger: 0, warn: 1 };

/** Every finding across the reports, worst first. */
export function rankFindings(reports: SourceReport[]): Array<Finding & { source: SourceReport }> {
  return reports
    .flatMap((source) => source.findings.map((f) => ({ ...f, source })))
    .sort((a, b) => TONE_RANK[a.tone] - TONE_RANK[b.tone]);
}
