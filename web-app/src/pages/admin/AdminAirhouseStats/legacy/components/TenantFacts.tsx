import type { ReactNode } from "react";
import type { TenantStats } from "@/services/api/airhouseStats";
import { AdminCount } from "../../../components/AdminCount";
import { relativeTime } from "../../../utils";
import { formatDuration } from "../../format";

const Fact = ({ label, children }: { label: string; children: ReactNode }) => (
  <div className='min-w-0'>
    <dt className='text-subtle-foreground'>{label}</dt>
    <dd className='truncate font-medium tabular-nums'>{children}</dd>
  </div>
);

/** A tenant's compaction state: the newest run, and how many in a row merged nothing. */
const CompactionFacts = ({ compaction: c }: { compaction: TenantStats["compaction"] }) => (
  <>
    <Fact label='Last maintenance run'>
      {c ? `${relativeTime(c.last_run_at)}, ${formatDuration(c.last_duration_ms)}` : "—"}
    </Fact>
    <Fact label='It stopped as'>{c?.last_stop_reason || "—"}</Fact>
    <Fact label='Runs in a row with no merge'>
      {c ? `${c.runs_without_merge} of ${c.runs_seen}` : "—"}
    </Fact>
  </>
);

/** The numbers behind a tenant's row that do not earn a column. */
export const TenantFacts = ({ tenant: t }: { tenant: TenantStats }) => (
  <dl className='grid grid-cols-2 gap-x-6 gap-y-2 sm:grid-cols-4'>
    <CompactionFacts compaction={t.compaction} />
    <Fact label='Files compaction cannot plan'>
      <AdminCount value={t.health?.unplannable_small_files} />
    </Fact>
    <Fact label='Small files'>
      <AdminCount value={t.health?.small_files} />
    </Fact>
    <Fact label='Snapshots kept'>
      <AdminCount value={t.health?.snapshot_depth} />
    </Fact>
    <Fact label='Tables with updates or deletes'>
      <AdminCount value={t.usage?.tables_upserting} />
    </Fact>
    <Fact label='Last write'>{relativeTime(t.usage?.last_write_at)}</Fact>
  </dl>
);
