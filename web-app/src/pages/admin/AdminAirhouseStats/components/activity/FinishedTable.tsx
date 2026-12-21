import { PulseIcon } from "@phosphor-icons/react";
import { Table, TableBody, TableCell, TableHeader, TableRow } from "@/components/ui/shadcn/table";
import type { Query, TenantNames } from "@/services/api/airhouseMonitor";
import { AdminCount } from "../../../components/AdminCount";
import { AdminEmptyState } from "../../../components/AdminEmptyState";
import { ADMIN_HEADER_ROW_CLASS, AdminTh } from "../../../components/AdminTable";
import { AdminToneTag } from "../../../components/AdminToneTag";
import { relativeTime } from "../../../utils";
import { optionalDuration } from "../../activityModel";
import { costDetails, cpuTime, dataRead, showCostColumns } from "../../costModel";
import { formatDuration } from "../../format";
import { MonitorTableBox } from "../MonitorSection";
import { TenantCell, TenantHeader } from "../TenantCells";
import { StatementCell } from "./StatementCell";

const Outcome = ({ row }: { row: Query }) =>
  row.outcome === "ok" ? (
    <span className='text-muted-foreground'>ok</span>
  ) : (
    <span className='flex flex-wrap items-center gap-1'>
      <AdminToneTag problem={{ label: row.outcome, tone: "danger" }} />
      {row.error_class && row.error_class !== row.outcome ? (
        <span className='font-mono text-muted-foreground'>{row.error_class}</span>
      ) : null}
    </span>
  );

/**
 * What else a statement cost, under its text: the figures that do not earn a column,
 * each only when the engine sent it. Nothing at all when it sent none.
 */
const CostDetails = ({ row, id }: { row: Query; id: string }) => {
  const details = costDetails(row);
  return details.length === 0 ? null : (
    <p
      className='mt-1 text-muted-foreground'
      data-testid={`admin-airhouse-monitor-${id}-cost-detail`}
    >
      {details.map((d) => `${d.label} ${d.value}`).join(" · ")}
    </p>
  );
};

/**
 * Finished statements: the slow ones, or the ones that failed. The two cost columns
 * (data read, CPU time) appear when any row has them: a list from an engine that sends
 * no figures is the table it was, with no column of dashes.
 */
export const FinishedTable = ({
  rows,
  showTenant,
  emptyTitle,
  id
}: {
  rows: (Query | (Query & TenantNames))[];
  showTenant: boolean;
  emptyTitle: string;
  /** Keys the test ids: "slow" or "failed". */
  id: string;
}) => {
  const cost = showCostColumns(rows);
  return rows.length === 0 ? (
    <AdminEmptyState
      size='inline'
      icon={PulseIcon}
      title={emptyTitle}
      data-testid={`admin-airhouse-monitor-${id}-empty`}
    />
  ) : (
    <MonitorTableBox>
      <Table className='text-xs' data-testid={`admin-airhouse-monitor-${id}`}>
        <TableHeader>
          <TableRow className={ADMIN_HEADER_ROW_CLASS}>
            <AdminTh>Finished</AdminTh>
            <TenantHeader show={showTenant} />
            <AdminTh align='right'>Elapsed</AdminTh>
            <AdminTh align='right' className='whitespace-normal'>
              Queue wait
            </AdminTh>
            <AdminTh align='right' className='whitespace-normal'>
              Lock wait
            </AdminTh>
            <AdminTh align='right'>Rows</AdminTh>
            {cost && <AdminTh align='right'>Data read</AdminTh>}
            {cost && <AdminTh align='right'>CPU time</AdminTh>}
            <AdminTh>Outcome</AdminTh>
            <AdminTh>Statement</AdminTh>
            <AdminTh>Pod</AdminTh>
          </TableRow>
        </TableHeader>
        <TableBody>
          {rows.map((row) => (
            <TableRow
              key={`${row.pod}-${row.query_id}-${row.finished_at}`}
              className='border-border-subtle hover:bg-transparent'
            >
              <TableCell
                className='whitespace-nowrap align-top tabular-nums'
                title={row.finished_at}
              >
                {relativeTime(row.finished_at)}
              </TableCell>
              <TenantCell row={row} show={showTenant} />
              <TableCell className='text-right tabular-nums align-top'>
                {formatDuration(row.elapsed_ms)}
              </TableCell>
              <TableCell className='text-right tabular-nums align-top text-muted-foreground'>
                {optionalDuration(row.queue_wait_ms)}
              </TableCell>
              <TableCell className='text-right tabular-nums align-top text-muted-foreground'>
                {optionalDuration(row.write_lock_wait_ms)}
              </TableCell>
              <TableCell className='text-right align-top'>
                <AdminCount value={row.rows} />
              </TableCell>
              {cost && (
                <TableCell
                  className='text-right tabular-nums align-top'
                  data-testid={`admin-airhouse-monitor-${id}-data-read`}
                >
                  {dataRead(row.bytes_read)}
                  {row.from_cache === true && (
                    <span
                      className='block text-muted-foreground'
                      data-testid={`admin-airhouse-monitor-${id}-from-cache`}
                    >
                      from cache
                    </span>
                  )}
                </TableCell>
              )}
              {cost && (
                <TableCell
                  className='text-right tabular-nums align-top'
                  data-testid={`admin-airhouse-monitor-${id}-cpu`}
                >
                  {cpuTime(row.cpu_seconds)}
                </TableCell>
              )}
              <TableCell className='align-top'>
                <Outcome row={row} />
              </TableCell>
              <StatementCell text={row.statement}>
                <CostDetails row={row} id={id} />
              </StatementCell>
              <TableCell className='align-top font-mono text-muted-foreground'>{row.pod}</TableCell>
            </TableRow>
          ))}
        </TableBody>
      </Table>
    </MonitorTableBox>
  );
};
