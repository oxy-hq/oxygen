import { CaretDownIcon, CaretRightIcon } from "@phosphor-icons/react";
import { TableCell, TableRow } from "@/components/ui/shadcn/table";
import type { TenantStats } from "@/services/api/airhouseStats";
import { AdminCount } from "../../../components/AdminCount";
import { ADMIN_ROW_CLASS } from "../../../components/AdminTable";
import { AdminToneTag } from "../../../components/AdminToneTag";
import { formatBytes, tenantName } from "../../format";
import { lastMerge, tenantProblems } from "../statsModel";

const TenantNameCell = ({ tenant: t, expanded }: { tenant: TenantStats; expanded: boolean }) => {
  const Caret = expanded ? CaretDownIcon : CaretRightIcon;
  return (
    <TableCell>
      <div className='flex items-center gap-2'>
        <Caret className='size-3 shrink-0 text-subtle-foreground' />
        <div className='min-w-0'>
          <div className='truncate font-medium'>{tenantName(t)}</div>
          {t.workspace_name ? (
            <div className='truncate font-mono text-subtle-foreground'>{t.tenant_id}</div>
          ) : null}
        </div>
      </div>
    </TableCell>
  );
};

/** One tenant's line in the table. Clicking it opens or closes its detail. */
export const TenantRow = ({
  tenant: t,
  expanded,
  showQueries,
  onToggle
}: {
  tenant: TenantStats;
  expanded: boolean;
  showQueries: boolean;
  onToggle: () => void;
}) => (
  <TableRow
    className={ADMIN_ROW_CLASS}
    data-testid={`admin-airhouse-stats-tenant-${t.tenant_id}`}
    aria-expanded={expanded}
    onClick={onToggle}
  >
    <TenantNameCell tenant={t} expanded={expanded} />
    <TableCell>
      <div className='flex flex-wrap gap-1'>
        {tenantProblems(t).map((problem) => (
          <AdminToneTag key={problem.label} problem={problem} />
        ))}
      </div>
    </TableCell>
    <TableCell className='text-right tabular-nums'>
      {t.usage ? formatBytes(t.usage.bytes) : "—"}
    </TableCell>
    <TableCell className='text-right'>
      <AdminCount value={t.usage?.rows} />
    </TableCell>
    <TableCell className='text-right'>
      <AdminCount value={t.usage?.writes_24h} />
    </TableCell>
    <TableCell className='text-right'>
      <AdminCount value={t.health?.live_files ?? t.usage?.live_files} />
    </TableCell>
    <TableCell className='text-right'>
      <AdminCount value={t.health?.backlog_files} />
    </TableCell>
    <TableCell className='text-muted-foreground tabular-nums'>{lastMerge(t.compaction)}</TableCell>
    {showQueries ? (
      <TableCell className='text-right'>
        <AdminCount value={t.queries?.total} />
      </TableCell>
    ) : null}
  </TableRow>
);
