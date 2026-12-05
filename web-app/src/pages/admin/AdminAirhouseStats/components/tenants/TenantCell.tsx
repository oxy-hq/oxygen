import { cn } from "@/libs/shadcn/utils";
import type { MonitorTenant } from "@/services/api/airhouseMonitor";
import { AdminCount } from "../../../components/AdminCount";
import { AdminToneTag } from "../../../components/AdminToneTag";
import { formatBytes, formatDuration } from "../../format";
import { lastMerge, type TenantColumnId, tenantLabel, tenantProblems } from "../../tenantsModel";

const TenantName = ({ tenant }: { tenant: MonitorTenant }) => {
  const label = tenantLabel(tenant);
  return (
    <div className='min-w-0'>
      <div className={cn("truncate font-medium", label.mono && "font-mono")} title={label.primary}>
        {label.primary}
      </div>
      {label.secondary ? (
        <div className='truncate text-muted-foreground'>{label.secondary}</div>
      ) : null}
    </div>
  );
};

/** The cells that come from the data-plane pods, and the writes count. */
const TrafficCell = ({ id, tenant: t }: { id: TenantColumnId; tenant: MonitorTenant }) => {
  switch (id) {
    case "queries":
      return <AdminCount value={t.traffic?.queries_1h} />;
    case "failed":
      return <AdminCount value={t.traffic ? t.traffic.failed_1h + t.traffic.timed_out_1h : null} />;
    case "p95":
      return (
        <span className='tabular-nums'>
          {t.traffic?.p95_ms == null ? "—" : formatDuration(t.traffic.p95_ms)}
        </span>
      );
    case "writes":
      return <AdminCount value={t.writes_24h} />;
    default:
      return null;
  }
};

/** What one cell of a tenant's row says, by column. */
export const TenantCell = ({ id, tenant: t }: { id: TenantColumnId; tenant: MonitorTenant }) => {
  switch (id) {
    case "tenant":
      return <TenantName tenant={t} />;
    case "attention":
      return (
        <div className='flex flex-wrap gap-1'>
          {tenantProblems(t).map((problem) => (
            <AdminToneTag key={problem.label} problem={problem} />
          ))}
        </div>
      );
    case "stored":
      return <span className='tabular-nums'>{t.storage ? formatBytes(t.storage.bytes) : "—"}</span>;
    case "waiting":
      return <AdminCount value={t.compaction?.backlog_files} />;
    case "merge":
      return <span className='text-muted-foreground tabular-nums'>{lastMerge(t.maintenance)}</span>;
    default:
      return <TrafficCell id={id} tenant={t} />;
  }
};
