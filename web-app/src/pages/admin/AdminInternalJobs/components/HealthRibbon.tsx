import { cn } from "@/libs/utils/cn";
import { ADMIN_TONE } from "@/pages/admin/components/adminTone";
import type {
  LatencyResponse,
  QueueStatsResponse,
  QueueStatusCounts
} from "@/services/api/internalJobs";
import type { HistorySample } from "../useInternalJobsHistory";
import { throughputSeries } from "../useInternalJobsHistory";
import { LatencyCells } from "./LatencyCells";
import { Sparkline } from "./Sparkline";

/**
 * **Every number names its window.** Queued and claimed are states a job is in now, so
 * they count every row; the four outcomes count the last 24 hours (Home's window) and
 * carry the retained total beneath. The ribbon used to print the retained total alone,
 * "1,836 failed", beside "224 failures, last 7 days" and Home's "73 in 24h": three
 * numbers for one thing, none saying which.
 *
 * Compact, single-strip health readout that replaces the old full-height KPI
 * grid + throughput chart. Realtime is context here, not the headline — the
 * jobs console below is where the work happens. Six dense status cells +
 * one trailing throughput sparkline give the at-a-glance "is it draining?"
 * answer in a fraction of the vertical space.
 */
export const HealthRibbon = ({
  stats,
  history,
  latency
}: {
  stats: QueueStatsResponse;
  history: HistorySample[];
  /** The 24 h latency reading; `null` while it has not answered, drawn as dashes. */
  latency: LatencyResponse | null;
}) => {
  const throughput = throughputSeries(history);
  const completedSeries = throughput.map((p) => p.completed);
  const failedSeries = throughput.map((p) => p.failed);
  const completedWin = completedSeries.reduce((a, b) => a + b, 0);
  const failedWin = failedSeries.reduce((a, b) => a + b, 0);

  return (
    <div className='flex flex-wrap items-stretch gap-px overflow-hidden border border-border/60 bg-border/60'>
      {CELLS.map((c) => (
        <Cell
          key={c.key}
          id={c.key}
          label={c.label}
          value={c.live ? stats.total[c.key] : stats.last_24h[c.key]}
          caption={c.live ? "now" : `24h · ${stats.total[c.key].toLocaleString("en-US")} retained`}
          tone={c.tone}
          emphasize={c.emphasize}
        />
      ))}
      <LatencyCells latency={latency} />
      <div className='flex flex-1 items-center justify-between gap-4 bg-card px-4 py-2'>
        <div className='flex flex-col'>
          <span className='font-semibold text-xs text-muted-foreground uppercase tracking-eyebrow'>
            Throughput · 5m
          </span>
          <div className='flex items-center gap-2 text-2xs tabular-nums'>
            <span className={ADMIN_TONE.ok.text}>+{completedWin} done</span>
            <span className='text-muted-foreground/40'>/</span>
            <span className={ADMIN_TONE.warn.text}>+{failedWin} failed</span>
          </div>
        </div>
        <div className='flex items-center gap-1'>
          <Sparkline data={completedSeries} toneClass={ADMIN_TONE.ok.text} width={72} height={26} />
          <Sparkline data={failedSeries} toneClass={ADMIN_TONE.warn.text} width={72} height={26} />
        </div>
      </div>
    </div>
  );
};

const Cell = ({
  id,
  label,
  value,
  caption,
  tone,
  emphasize
}: {
  id: string;
  label: string;
  value: number;
  caption: string;
  tone: string;
  emphasize?: boolean;
}) => (
  <div
    className='flex min-w-20 flex-col justify-center bg-card px-4 py-2'
    data-testid={`admin-internal-jobs-ribbon-${id}`}
  >
    <span className='font-semibold text-xs text-muted-foreground uppercase tracking-eyebrow'>
      {label}
    </span>
    <span
      className={cn(
        "font-semibold text-md tabular-nums tracking-tight",
        emphasize && value > 0 ? tone : "text-foreground"
      )}
    >
      {value.toLocaleString("en-US")}
    </span>
    <span className='text-3xs text-muted-foreground tabular-nums'>{caption}</span>
  </div>
);

const CELLS: Array<{
  key: keyof QueueStatusCounts;
  label: string;
  tone: string;
  emphasize?: boolean;
  /** A state a job is in now (every row counts), not an outcome counted over 24h. */
  live?: boolean;
}> = [
  { key: "queued", label: "Queued", tone: "text-foreground", live: true },
  { key: "claimed", label: "Claimed", tone: ADMIN_TONE.info.text, emphasize: true, live: true },
  { key: "completed", label: "Completed", tone: ADMIN_TONE.ok.text },
  { key: "failed", label: "Failed", tone: ADMIN_TONE.warn.text, emphasize: true },
  { key: "cancelled", label: "Cancelled", tone: ADMIN_TONE.muted.text },
  { key: "dead", label: "Dead", tone: ADMIN_TONE.danger.text, emphasize: true }
];
