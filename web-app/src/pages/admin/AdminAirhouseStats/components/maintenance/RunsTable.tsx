import { BroomIcon } from "@phosphor-icons/react";
import { Table, TableBody, TableCell, TableHeader, TableRow } from "@/components/ui/shadcn/table";
import type { MaintenanceRun, TenantNames } from "@/services/api/airhouseMonitor";
import { AdminCount } from "../../../components/AdminCount";
import { AdminEmptyState } from "../../../components/AdminEmptyState";
import { ADMIN_HEADER_ROW_CLASS, AdminTh } from "../../../components/AdminTable";
import { AdminToneTag } from "../../../components/AdminToneTag";
import { relativeTime } from "../../../utils";
import { formatBytes, formatDuration } from "../../format";
import { mergedNothing } from "../../maintenanceModel";
import { MonitorTableBox } from "../MonitorSection";
import { TenantCell, TenantHeader } from "../TenantCells";

type Row = MaintenanceRun | (MaintenanceRun & TenantNames);

const StoppedAs = ({ run }: { run: Row }) => (
  <>
    {mergedNothing(run) ? (
      <AdminToneTag problem={{ label: run.stop_reason || "merged nothing", tone: "danger" }} />
    ) : (
      <span className='text-muted-foreground'>{run.stop_reason || "—"}</span>
    )}
    {run.units_failed > 0 ? (
      <span className='text-status-error'> {run.units_failed} failed</span>
    ) : null}
  </>
);

const RunRow = ({ run, showTenant }: { run: Row; showTenant: boolean }) => (
  <TableRow
    className='border-border-subtle hover:bg-transparent'
    data-testid='admin-airhouse-monitor-run'
  >
    <TableCell className='tabular-nums' title={run.started_at}>
      {relativeTime(run.started_at)}
      {run.dry_run ? <span className='text-subtle-foreground'> (dry run)</span> : null}
    </TableCell>
    <TenantCell row={run} show={showTenant} />
    <TableCell className='text-right tabular-nums'>{formatDuration(run.duration_ms)}</TableCell>
    <TableCell className='text-right'>
      <AdminCount value={run.files_eliminated} />
    </TableCell>
    <TableCell className='text-right'>
      <AdminCount value={run.backlog_files_before} />
    </TableCell>
    <TableCell className='text-right'>
      <AdminCount value={run.backlog_files_after} />
    </TableCell>
    <TableCell className='text-right tabular-nums'>
      {run.bytes_reclaimed > 0 ? formatBytes(run.bytes_reclaimed) : "—"}
    </TableCell>
    <TableCell>
      <StoppedAs run={run} />
    </TableCell>
  </TableRow>
);

/** Airhouse's maintenance runs, newest first: what each merged and why it stopped. */
export const RunsTable = ({
  runs,
  showTenant,
  emptyTitle = "No maintenance runs recorded."
}: {
  runs: Row[];
  showTenant: boolean;
  emptyTitle?: string;
}) =>
  runs.length === 0 ? (
    <AdminEmptyState
      size='inline'
      icon={BroomIcon}
      title={emptyTitle}
      data-testid='admin-airhouse-monitor-runs-empty'
    />
  ) : (
    <MonitorTableBox>
      <Table
        className='text-xs'
        containerClassName='max-h-96 overflow-y-auto'
        data-testid='admin-airhouse-monitor-runs'
      >
        <TableHeader className='sticky top-0 z-10 bg-card shadow-[0_1px_0_var(--border)]'>
          <TableRow className={ADMIN_HEADER_ROW_CLASS}>
            <AdminTh>Started</AdminTh>
            <TenantHeader show={showTenant} />
            <AdminTh align='right'>Took</AdminTh>
            <AdminTh align='right'>Files merged away</AdminTh>
            <AdminTh align='right'>Waiting before</AdminTh>
            <AdminTh align='right'>Waiting after</AdminTh>
            <AdminTh align='right'>Reclaimed</AdminTh>
            <AdminTh>Stopped as</AdminTh>
          </TableRow>
        </TableHeader>
        <TableBody>
          {runs.map((run) => (
            <RunRow
              key={`${"tenant_id" in run ? run.tenant_id : ""}-${run.started_at}`}
              run={run}
              showTenant={showTenant}
            />
          ))}
        </TableBody>
      </Table>
    </MonitorTableBox>
  );
