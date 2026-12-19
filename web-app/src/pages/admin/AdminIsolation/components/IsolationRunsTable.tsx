import { Link } from "react-router-dom";
import { Table, TableBody, TableCell, TableHeader, TableRow } from "@/components/ui/shadcn/table";
import { cn } from "@/libs/shadcn/utils";
import ROUTES from "@/libs/utils/routes";
import type { IsolationRun } from "@/services/api/adminIsolation";
import { AdminStatusPill } from "../../components/AdminStatusPill";
import { ADMIN_HEADER_ROW_CLASS, ADMIN_ROW_CLASS, AdminTh } from "../../components/AdminTable";
import { ADMIN_TONE } from "../../components/adminTone";
import { CopyableId } from "../../components/CopyableId";
import { formatCount, relativeTime } from "../../utils";
import { exitLabel, formatMs, KIND_LABEL, runStatus, SLOW_ACQUIRE_MS } from "../isolationModel";
import { IsolationRunError } from "./IsolationRunError";

const DASH = <span className='text-subtle-foreground'>—</span>;

/** The isolated runs, one line each: what ran, where, how long the sandbox took. */
export function IsolationRunsTable({ runs }: { runs: IsolationRun[] }) {
  return (
    <Table data-testid='admin-isolation-runs'>
      <TableHeader>
        <TableRow className={ADMIN_HEADER_ROW_CLASS}>
          <AdminTh>Run</AdminTh>
          <AdminTh>Organization</AdminTh>
          <AdminTh>Status</AdminTh>
          <AdminTh>Sandbox</AdminTh>
          <AdminTh align='right'>Acquire</AdminTh>
          <AdminTh align='right'>Model calls</AdminTh>
          <AdminTh align='right'>Tokens out</AdminTh>
        </TableRow>
      </TableHeader>
      <TableBody>
        {runs.map((run) => (
          <IsolationRunRow key={run.id} run={run} />
        ))}
      </TableBody>
    </Table>
  );
}

function IsolationRunRow({ run }: { run: IsolationRun }) {
  const status = runStatus(run.status);
  return (
    <TableRow className={ADMIN_ROW_CLASS} data-testid={`admin-isolation-run-${run.id}`}>
      <RunCell run={run} />
      <OrgCell run={run} />
      <TableCell className='align-top'>
        <AdminStatusPill
          tone={status.tone}
          label={status.label}
          data-testid={`admin-isolation-run-status-${run.id}`}
        />
      </TableCell>
      <SandboxCell run={run} />
      <AcquireCell ms={run.acquire_ms} />
      <ModelCallsCell run={run} />
      <TableCell className='text-right align-top text-xs tabular-nums'>
        {run.output_tokens === null ? DASH : formatCount(run.output_tokens)}
      </TableCell>
    </TableRow>
  );
}

/** What ran and when, its id, and its error when it failed. */
function RunCell({ run }: { run: IsolationRun }) {
  return (
    <TableCell className='max-w-md align-top'>
      <div className='flex flex-col gap-0.5'>
        <span className='flex items-center gap-2 text-xs'>
          <span className='font-medium'>{KIND_LABEL[run.kind] ?? run.kind}</span>
          <span className='text-muted-foreground' title={run.created_at}>
            {relativeTime(run.created_at)}
          </span>
        </span>
        <CopyableId value={run.id} className='text-xs' />
        {run.error_message ? (
          <IsolationRunError runId={run.id} message={run.error_message} />
        ) : null}
      </div>
    </TableCell>
  );
}

function OrgCell({ run }: { run: IsolationRun }) {
  return (
    <TableCell className='align-top text-xs'>
      {run.org_id ? (
        <Link
          to={ROUTES.ADMIN.ORG_DETAIL(run.org_id)}
          className='hover:underline'
          data-testid={`admin-isolation-run-org-${run.id}`}
        >
          {run.org_name ?? run.org_slug ?? run.org_id}
        </Link>
      ) : (
        <span className='text-muted-foreground italic'>no org</span>
      )}
      <div className='text-muted-foreground'>{run.workspace_name ?? run.workspace_id}</div>
    </TableCell>
  );
}

/** The environment, backend and exit, from the report a finished run carries. */
function SandboxCell({ run }: { run: IsolationRun }) {
  if (!run.backend && !run.env_id) {
    return <TableCell className='align-top text-xs'>{DASH}</TableCell>;
  }
  return (
    <TableCell className='align-top text-muted-foreground text-xs'>
      <div className='font-mono'>{run.env_id ?? "—"}</div>
      <div>
        {[run.backend, exitLabel(run)].filter(Boolean).join(" · ")}
        {run.release_error ? (
          <span className={ADMIN_TONE.danger.text}> · release failed</span>
        ) : null}
      </div>
    </TableCell>
  );
}

/** Amber past `SLOW_ACQUIRE_MS`: no warm sandbox was ready. */
function AcquireCell({ ms }: { ms: number | null }) {
  const slow = ms !== null && ms >= SLOW_ACQUIRE_MS;
  return (
    <TableCell
      className={cn(
        "text-right align-top text-xs tabular-nums",
        slow && cn("font-medium", ADMIN_TONE.warn.text)
      )}
    >
      {formatMs(ms) ?? DASH}
    </TableCell>
  );
}

/** The proxy's tally: calls, and how many the provider refused. */
function ModelCallsCell({ run }: { run: IsolationRun }) {
  return (
    <TableCell className='text-right align-top text-xs tabular-nums'>
      {run.model_calls === null ? DASH : formatCount(run.model_calls)}
      {run.failed_model_calls ? (
        <div className={ADMIN_TONE.danger.text}>{formatCount(run.failed_model_calls)} refused</div>
      ) : null}
    </TableCell>
  );
}
