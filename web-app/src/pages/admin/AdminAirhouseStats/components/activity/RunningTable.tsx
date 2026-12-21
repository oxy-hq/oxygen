import { PulseIcon } from "@phosphor-icons/react";
import { useState } from "react";
import { Table, TableBody, TableCell, TableHeader, TableRow } from "@/components/ui/shadcn/table";
import type { Statement, TenantNames } from "@/services/api/airhouseMonitor";
import { AdminEmptyState } from "../../../components/AdminEmptyState";
import { ADMIN_HEADER_ROW_CLASS, AdminTh } from "../../../components/AdminTable";
import { AdminToneTag } from "../../../components/AdminToneTag";
import { STATE_LABEL } from "../../activityModel";
import { cancelTargetOf } from "../../cancelModel";
import { progress } from "../../costModel";
import { formatDuration } from "../../format";
import { MonitorTableBox } from "../MonitorSection";
import { TenantCell, TenantHeader } from "../TenantCells";
import { CancelStatementButton } from "./CancelStatementButton";
import { StatementCell } from "./StatementCell";

const State = ({ state }: { state: Statement["state"] }) =>
  state === "waiting_write_lock" ? (
    <AdminToneTag problem={{ label: STATE_LABEL[state], tone: "warn" }} />
  ) : (
    <span className={state === "queued" ? "text-muted-foreground" : undefined}>
      {STATE_LABEL[state]}
    </span>
  );

/** How far the statement is, beside its elapsed time. Nothing when the engine does not say. */
const Progress = ({ percent }: { percent: number | undefined }) => {
  const text = progress(percent);
  return text === null ? null : (
    <span
      className='ml-2 text-muted-foreground'
      data-testid='admin-airhouse-monitor-progress'
      title='How far the statement is, as the engine estimates it'
    >
      {text}
    </span>
  );
};

/**
 * Statements running now, longest first. With `cancellable`, each row that can
 * be cancelled has a Cancel control; once one try says the deployment cannot
 * cancel, every control is disabled with the server's reason.
 */
export const RunningTable = ({
  rows,
  showTenant,
  cancellable = false
}: {
  rows: (Statement | (Statement & TenantNames))[];
  showTenant: boolean;
  cancellable?: boolean;
}) => {
  const [off, setOff] = useState<string | null>(null);
  return rows.length === 0 ? (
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
            {cancellable && (
              <AdminTh>
                <span className='sr-only'>Actions</span>
              </AdminTh>
            )}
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
                <Progress percent={row.progress_percent} />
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
              {cancellable && (
                <TableCell className='align-top'>
                  <RowCancel row={row} off={off} onOff={setOff} />
                </TableCell>
              )}
            </TableRow>
          ))}
        </TableBody>
      </Table>
    </MonitorTableBox>
  );
};

const RowCancel = ({
  row,
  off,
  onOff
}: {
  row: Statement | (Statement & TenantNames);
  off: string | null;
  onOff: (reason: string) => void;
}) => {
  const target = cancelTargetOf(row);
  return target ? <CancelStatementButton target={target} off={off} onOff={onOff} /> : null;
};
