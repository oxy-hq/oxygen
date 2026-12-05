import { PulseIcon } from "@phosphor-icons/react";
import { Table, TableBody, TableCell, TableHeader, TableRow } from "@/components/ui/shadcn/table";
import type { StatementStat, TenantNames } from "@/services/api/airhouseMonitor";
import { AdminCount } from "../../../components/AdminCount";
import { AdminEmptyState } from "../../../components/AdminEmptyState";
import { ADMIN_HEADER_ROW_CLASS, AdminTh } from "../../../components/AdminTable";
import { shares } from "../../activityModel";
import { formatDuration } from "../../format";
import { MonitorTableBox } from "../MonitorSection";
import { TenantCell, TenantHeader } from "../TenantCells";
import { StatementCell } from "./StatementCell";

/** Statements by total time since the pods started. */
export const TopTable = ({
  rows,
  showTenant
}: {
  rows: (StatementStat | (StatementStat & TenantNames))[];
  showTenant: boolean;
}) => {
  if (rows.length === 0) {
    return (
      <AdminEmptyState
        size='inline'
        icon={PulseIcon}
        title='No statements recorded yet.'
        data-testid='admin-airhouse-monitor-top-empty'
      />
    );
  }
  const share = shares(rows.map((row) => row.total_ms));
  return (
    <MonitorTableBox>
      <Table className='text-xs' data-testid='admin-airhouse-monitor-top'>
        <TableHeader>
          <TableRow className={ADMIN_HEADER_ROW_CLASS}>
            <TenantHeader show={showTenant} />
            <AdminTh>Statement</AdminTh>
            <AdminTh align='right'>Calls</AdminTh>
            <AdminTh className='min-w-32'>Total time</AdminTh>
            <AdminTh align='right'>Mean</AdminTh>
            <AdminTh align='right'>Max</AdminTh>
            <AdminTh align='right'>Errors</AdminTh>
            <AdminTh align='right'>Rows</AdminTh>
          </TableRow>
        </TableHeader>
        <TableBody>
          {rows.map((row, i) => (
            <TableRow
              key={`${"tenant_id" in row ? row.tenant_id : ""}-${row.fingerprint}`}
              className='border-border-subtle hover:bg-transparent'
            >
              <TenantCell row={row} show={showTenant} />
              <StatementCell text={row.statement} />
              <TableCell className='text-right align-top'>
                <AdminCount value={row.calls} />
              </TableCell>
              <TableCell className='align-top'>
                <span className='tabular-nums'>{formatDuration(row.total_ms)}</span>
                <div className='mt-1 h-1 bg-muted' aria-hidden>
                  <div
                    className='h-full bg-foreground'
                    style={{ width: `${Math.max(share[i] * 100, 1)}%` }}
                  />
                </div>
              </TableCell>
              <TableCell className='text-right tabular-nums align-top'>
                {formatDuration(row.mean_ms)}
              </TableCell>
              <TableCell className='text-right tabular-nums align-top'>
                {formatDuration(row.max_ms)}
              </TableCell>
              <TableCell className='text-right align-top'>
                <AdminCount value={row.errors} />
              </TableCell>
              <TableCell className='text-right align-top'>
                <AdminCount value={row.rows} />
              </TableCell>
            </TableRow>
          ))}
        </TableBody>
      </Table>
    </MonitorTableBox>
  );
};
