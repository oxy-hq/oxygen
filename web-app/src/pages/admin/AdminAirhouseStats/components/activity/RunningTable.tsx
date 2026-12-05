import { PulseIcon } from "@phosphor-icons/react";
import { Table, TableBody, TableCell, TableHeader, TableRow } from "@/components/ui/shadcn/table";
import type { Statement, TenantNames } from "@/services/api/airhouseMonitor";
import { AdminEmptyState } from "../../../components/AdminEmptyState";
import { ADMIN_HEADER_ROW_CLASS, AdminTh } from "../../../components/AdminTable";
import { AdminToneTag } from "../../../components/AdminToneTag";
import { STATE_LABEL } from "../../activityModel";
import { formatDuration } from "../../format";
import { MonitorTableBox } from "../MonitorSection";
import { TenantCell, TenantHeader } from "../TenantCells";
import { StatementCell } from "./StatementCell";

const State = ({ state }: { state: Statement["state"] }) =>
  state === "waiting_write_lock" ? (
    <AdminToneTag problem={{ label: STATE_LABEL[state], tone: "warn" }} />
  ) : (
    <span className={state === "queued" ? "text-muted-foreground" : undefined}>
      {STATE_LABEL[state]}
    </span>
  );

/** Statements running now, longest first. */
export const RunningTable = ({
  rows,
  showTenant
}: {
  rows: (Statement | (Statement & TenantNames))[];
  showTenant: boolean;
}) =>
  rows.length === 0 ? (
    <AdminEmptyState
      size='inline'
      icon={PulseIcon}
      title='Nothing is running.'
      data-testid='admin-airhouse-monitor-running-empty'
    />
  ) : (
    <MonitorTableBox>
      <Table className='text-xs' data-testid='admin-airhouse-monitor-running'>
        <TableHeader>
          <TableRow className={ADMIN_HEADER_ROW_CLASS}>
            <AdminTh>State</AdminTh>
            <AdminTh align='right'>Elapsed</AdminTh>
            <AdminTh align='right'>In state</AdminTh>
            <TenantHeader show={showTenant} />
            <AdminTh>User</AdminTh>
            <AdminTh>Op</AdminTh>
            <AdminTh>Statement</AdminTh>
            <AdminTh>Pod</AdminTh>
          </TableRow>
        </TableHeader>
        <TableBody>
          {rows.map((row) => (
            <TableRow
              key={`${row.pod}-${row.query_id}`}
              className='border-border-subtle hover:bg-transparent'
            >
              <TableCell className='whitespace-nowrap align-top'>
                <State state={row.state} />
              </TableCell>
              <TableCell className='text-right tabular-nums align-top'>
                {formatDuration(row.elapsed_ms)}
              </TableCell>
              <TableCell className='text-right tabular-nums align-top text-muted-foreground'>
                {formatDuration(row.state_ms)}
              </TableCell>
              <TenantCell row={row} show={showTenant} />
              <TableCell className='align-top'>{row.user ?? "—"}</TableCell>
              <TableCell className='align-top font-mono text-muted-foreground'>
                {row.op ?? "—"}
              </TableCell>
              <StatementCell text={row.statement} />
              <TableCell className='align-top font-mono text-muted-foreground'>{row.pod}</TableCell>
            </TableRow>
          ))}
        </TableBody>
      </Table>
    </MonitorTableBox>
  );
