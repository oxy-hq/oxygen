import type {
  ConstraintViolation,
  DecisionProgress,
  DecisionRunListItem,
  DecisionRunStatus,
  MetricDiff,
  ParameterValue
} from "@/types/decision";

export const STATUS_LABELS: Record<DecisionRunStatus, string> = {
  queued: "Queued",
  running: "Running",
  done: "Done",
  partial: "Partial",
  failed: "Failed",
  cancelled: "Cancelled"
};

export const MODE_LABELS: Record<string, string> = {
  evaluate: "Evaluate",
  optimize: "Optimize",
  backtest: "Backtest"
};

export const isLive = (status: string) => status === "queued" || status === "running";

/** Batches done as a share of those planned; `null` before the run plans any. */
export function progressPercent(p: DecisionProgress): number | null {
  if (!p.batches_planned) return null;
  return Math.min(100, Math.round((100 * p.batches_done) / p.batches_planned));
}

export function progressLabel(status: string, p: DecisionProgress): string {
  if (status === "queued") return "Waiting for a worker";
  if (p.batches_planned) return `${p.batches_done} of ${p.batches_planned} batches`;
  if (p.batches_done > 0) return `${p.batches_done} batches`;
  return status === "running" ? "Preparing inputs" : "—";
}

/** A number as people read it: thousands separated, at most 2 decimals. */
export function formatNumber(n: number | null | undefined): string {
  if (n === null || n === undefined || !Number.isFinite(n)) return "—";
  const digits = Math.abs(n) >= 100 ? 0 : 2;
  return n.toLocaleString("en-US", { maximumFractionDigits: digits });
}

/** A difference, always signed: `+24,544`, `−3.5`. */
export function formatSigned(n: number | null | undefined): string {
  if (n === null || n === undefined || !Number.isFinite(n)) return "—";
  const body = formatNumber(Math.abs(n));
  if (n > 0) return `+${body}`;
  if (n < 0) return `−${body}`;
  return body;
}

/**
 * A broken constraint's value against its bound and by how much. A side the server could
 * not evaluate is `null`, with no margin: say so rather than a distance of 0.
 */
export function describeViolation(v: ConstraintViolation): string {
  if (v.lhs === null) {
    return v.rhs === null
      ? "could not be evaluated"
      : `could not be evaluated (against ${formatNumber(v.rhs)})`;
  }
  if (v.rhs === null) return `${formatNumber(v.lhs)} against a bound that could not be evaluated`;
  const off = v.margin === null ? "" : ` (off by ${formatNumber(Math.abs(v.margin))})`;
  return `${formatNumber(v.lhs)} against ${formatNumber(v.rhs)}${off}`;
}

export function formatValue(v: ParameterValue | undefined): string {
  if (v === undefined) return "—";
  return typeof v === "number" ? formatNumber(v) : String(v);
}

export interface ParameterChange {
  name: string;
  from: ParameterValue | undefined;
  to: ParameterValue;
}

/** The parameters `to` moves away from `from`, in `to`'s key order. */
export function changedParameters(
  from: Record<string, ParameterValue>,
  to: Record<string, ParameterValue>
): ParameterChange[] {
  return Object.entries(to)
    .filter(([name, value]) => from[name] !== value)
    .map(([name, value]) => ({ name, from: from[name], to: value }));
}

export function describeChanges(changes: ParameterChange[]): string {
  if (changes.length === 0) return "Keep the live parameters";
  return changes.map((c) => `${c.name} ${formatValue(c.from)} → ${formatValue(c.to)}`).join(" · ");
}

/** A paired difference's interval, when the run tested it. */
export function intervalOf(d: MetricDiff): [number, number] | null {
  const inf = d.inference;
  return inf && "interval" in inf ? inf.interval : null;
}

/** Whether the interval excludes zero: the difference is more than noise. */
export function isSignificant(d: MetricDiff): boolean {
  const ci = intervalOf(d);
  return ci !== null && (ci[0] > 0 || ci[1] < 0);
}

export function formatInterval(d: MetricDiff): string {
  const ci = intervalOf(d);
  if (!ci) return "";
  return `(${formatSigned(ci[0])} to ${formatSigned(ci[1])})`;
}

/** The one-line result a runs-list row shows. */
export function resultLine(run: DecisionRunListItem): string {
  switch (run.status) {
    case "failed":
      return run.error ?? "Failed";
    case "cancelled":
      return "Cancelled";
    case "queued":
    case "running":
      return "In progress";
    default:
      break;
  }
  const prefix = run.status === "partial" ? "Partial: " : "";
  if (run.suggestion) {
    return (
      prefix +
      describeChanges(changedParameters(run.suggestion.baseline, run.suggestion.parameters))
    );
  }
  if (run.reach) return `${prefix}Result withheld for your access (open the run for why)`;
  if (run.mode === "evaluate") {
    const evaluated = Math.max(0, run.candidates - 1);
    return `${prefix}${evaluated} candidate${evaluated === 1 ? "" : "s"} evaluated against live`;
  }
  if (run.mode === "backtest") return `${prefix}Backtest report ready`;
  return `${prefix}No feasible candidate`;
}

/** `2 min ago`, `3 h ago`, else the date. */
export function relativeTime(iso: string | null, now: Date = new Date()): string {
  if (!iso) return "—";
  const then = new Date(iso);
  const seconds = Math.round((now.getTime() - then.getTime()) / 1000);
  if (seconds < 60) return "just now";
  if (seconds < 3600) return `${Math.floor(seconds / 60)} min ago`;
  if (seconds < 86_400) return `${Math.floor(seconds / 3600)} h ago`;
  return then.toLocaleDateString("en-US", { month: "short", day: "numeric" });
}

/** Wall time between two instants, `4 min 12 s`; `null` without both. */
export function duration(start: string | null, end: string | null): string | null {
  if (!start || !end) return null;
  const s = Math.max(0, Math.round((new Date(end).getTime() - new Date(start).getTime()) / 1000));
  if (s < 60) return `${s} s`;
  const m = Math.floor(s / 60);
  if (m < 60) return `${m} min ${s % 60} s`;
  return `${Math.floor(m / 60)} h ${m % 60} min`;
}

/** Whether the run kept per-entity detail that can be read back. */
export function hasDetail(detailStatus: string | null): boolean {
  return detailStatus?.startsWith("written") ?? false;
}
