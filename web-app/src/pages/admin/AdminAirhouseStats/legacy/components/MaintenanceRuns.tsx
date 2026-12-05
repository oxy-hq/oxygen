import { BroomIcon } from "@phosphor-icons/react";
import { Table, TableBody, TableCell, TableHeader, TableRow } from "@/components/ui/shadcn/table";
import type { MaintenanceRun, StatsSource } from "@/services/api/airhouseStats";
import { AdminCount } from "../../../components/AdminCount";
import { AdminEmptyState } from "../../../components/AdminEmptyState";
import { ADMIN_HEADER_ROW_CLASS, AdminTh } from "../../../components/AdminTable";
import { AdminToneTag } from "../../../components/AdminToneTag";
import { relativeTime } from "../../../utils";
import { formatBytes, formatDuration, tenantName } from "../../format";
import { StatsNotRead } from "./StatsNotRead";
import { StatsTableBox } from "./StatsSection";

/** A run that planned work and merged none of it. Dry runs merge nothing by design. */
const mergedNothing = (run: MaintenanceRun) =>
  !run.dry_run &&
  run.files_eliminated === 0 &&
  (run.backlog_files_before > 0 || run.stop_reason.toLowerCase() === "stalled");

/** Airhouse's maintenance runs, newest first: what each merged and why it stopped. */
export const MaintenanceRuns = ({
  runs,
  source
}: {
  runs: MaintenanceRun[];
  source: StatsSource;
}) => {
  if (source.state !== "ok")
    return <StatsNotRead id='runs' what='Maintenance runs' source={source} />;
  if (runs.length === 0) {
    return (
      <AdminEmptyState
        size='inline'
        icon={BroomIcon}
        title='No maintenance runs recorded.'
        data-testid='admin-airhouse-stats-runs-empty'
      />
    );
  }
  return (
    <StatsTableBox className='max-h-96 overflow-y-auto'>
      <Table className='text-xs'>
        <TableHeader>
          <TableRow className={ADMIN_HEADER_ROW_CLASS}>
            <AdminTh>Started</AdminTh>
            <AdminTh>Tenant</AdminTh>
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
            <TableRow
              key={`${run.tenant_id}-${run.started_at}`}
              className='border-border-subtle hover:bg-transparent'
              data-testid='admin-airhouse-stats-run'
            >
              <TableCell className='tabular-nums' title={run.started_at}>
                {relativeTime(run.started_at)}
              </TableCell>
              <TableCell>
                {tenantName({ ...run, org_name: null })}
                {run.dry_run ? <span className='text-subtle-foreground'> (dry run)</span> : null}
              </TableCell>
              <TableCell className='text-right tabular-nums'>
                {formatDuration(run.duration_ms)}
              </TableCell>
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
                {mergedNothing(run) ? (
                  <AdminToneTag
                    problem={{ label: run.stop_reason || "merged nothing", tone: "danger" }}
                  />
                ) : (
                  <span className='text-muted-foreground'>{run.stop_reason || "—"}</span>
                )}
                {run.units_failed > 0 ? (
                  <span className='text-status-error'> {run.units_failed} failed</span>
                ) : null}
              </TableCell>
            </TableRow>
          ))}
        </TableBody>
      </Table>
    </StatsTableBox>
  );
};
