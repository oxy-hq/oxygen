import { ArrowLineUpIcon, PauseIcon, PlayIcon } from "@phosphor-icons/react";
import { useState } from "react";
import { toast } from "sonner";
import {
  airhouseErrorMessage,
  airhouseErrorStatus,
  useAirhouseMaintenance,
  useChangeAirhouseMaintenance
} from "@/hooks/api/airhouse/useAdminAirhouse";
import type { AirhouseFleetRow } from "@/services/api/airhouseAdmin";
import { ExpandableText } from "../../AdminAirhouseStats/components/ExpandableText";
import {
  failureOf,
  formatTime,
  NO_ROUTE_COPY,
  PAUSE_COPY,
  RUN_COPY,
  type TenantMaintenance
} from "../maintenanceModel";
import { PauseMaintenanceDialog } from "./PauseMaintenanceDialog";

const buttonClass =
  "inline-flex items-center gap-1 border px-2 py-1 text-xs outline-none transition-colors hover:bg-accent focus-visible:ring-2 focus-visible:ring-ring/50 disabled:opacity-50";

/**
 * One warehouse's background maintenance: whether it is paused, and the controls to
 * pause it, resume it or move it to the front of the next cycle.
 *
 * An Airhouse build with no maintenance route is a sentence and disabled controls, not an
 * error, as for the query limits.
 */
export const AirhouseTenantMaintenance = ({ row }: { row: AirhouseFleetRow }) => {
  const [pausing, setPausing] = useState(false);
  const maintenance = useAirhouseMaintenance(row.workspace_id);
  const change = useChangeAirhouseMaintenance(row.workspace_id);
  const failure = maintenance.isError ? failureOf(airhouseErrorStatus(maintenance.error)) : null;
  const state = maintenance.data;
  const paused = state?.paused === true;
  const locked = !state || change.isPending;

  const act = async (what: "run" | { paused: false }, done: string, fallback: string) => {
    try {
      await change.mutateAsync(what);
      toast.success(done);
    } catch (err) {
      toast.error(airhouseErrorMessage(err, fallback));
    }
  };

  return (
    <section
      className='flex min-w-0 flex-col gap-2 border-t pt-3'
      data-testid='admin-airhouse-maintenance'
    >
      <div className='flex flex-wrap items-center justify-between gap-2'>
        <h3 className='font-semibold text-muted-foreground text-xs uppercase tracking-eyebrow'>
          Maintenance
        </h3>
        <Controls
          paused={paused}
          locked={locked}
          onPause={() => setPausing(true)}
          onResume={() =>
            void act(
              { paused: false },
              `Maintenance resumed for ${row.workspace_name}`,
              "Could not resume maintenance."
            )
          }
          onRun={() =>
            void act(
              "run",
              `${row.workspace_name} goes first in the next cycle`,
              "Could not ask for a run."
            )
          }
        />
      </div>

      {maintenance.isPending && (
        <p
          className='text-muted-foreground text-xs'
          data-testid='admin-airhouse-maintenance-loading'
        >
          Reading maintenance…
        </p>
      )}

      {failure === "no-route" && (
        <p
          className='text-muted-foreground text-xs'
          data-testid='admin-airhouse-maintenance-no-route'
        >
          {NO_ROUTE_COPY}
        </p>
      )}

      {failure === "other" && (
        <ReadFailure
          message={airhouseErrorMessage(maintenance.error, "Could not read maintenance.")}
          retrying={maintenance.isFetching}
          onRetry={() => void maintenance.refetch()}
        />
      )}

      {state && <State state={state} />}

      {pausing && (
        <PauseMaintenanceDialog
          workspaceId={row.workspace_id}
          workspaceName={row.workspace_name}
          onClose={() => setPausing(false)}
        />
      )}
    </section>
  );
};

/** Pause or resume, whichever applies, and run first (not while paused). */
const Controls = ({
  paused,
  locked,
  onPause,
  onResume,
  onRun
}: {
  paused: boolean;
  locked: boolean;
  onPause: () => void;
  onResume: () => void;
  onRun: () => void;
}) => (
  <div className='flex gap-2'>
    {paused ? (
      <button
        type='button'
        onClick={onResume}
        disabled={locked}
        className={buttonClass}
        data-testid='admin-airhouse-maintenance-resume'
      >
        <PlayIcon className='size-3' />
        Resume
      </button>
    ) : (
      <button
        type='button'
        onClick={onPause}
        disabled={locked}
        className={buttonClass}
        data-testid='admin-airhouse-maintenance-pause'
      >
        <PauseIcon className='size-3' />
        Pause
      </button>
    )}
    <button
      type='button'
      onClick={onRun}
      disabled={locked || paused}
      className={buttonClass}
      data-testid='admin-airhouse-maintenance-run'
    >
      <ArrowLineUpIcon className='size-3' />
      Run first
    </button>
  </div>
);

/** A read that failed for any reason but a missing route: why, and a retry. */
const ReadFailure = ({
  message,
  retrying,
  onRetry
}: {
  message: string;
  retrying: boolean;
  onRetry: () => void;
}) => (
  <div
    className='flex flex-col gap-1 text-destructive'
    role='alert'
    data-testid='admin-airhouse-maintenance-error'
  >
    <ExpandableText text={message} data-testid='admin-airhouse-maintenance-error-text' />
    <div>
      <button
        type='button'
        onClick={onRetry}
        disabled={retrying}
        className={buttonClass}
        data-testid='admin-airhouse-maintenance-retry'
      >
        Try again
      </button>
    </div>
  </div>
);

/** What the engine says now, and what the controls would and would not do. */
const State = ({ state }: { state: TenantMaintenance }) => (
  <div className='flex min-w-0 flex-col gap-1 text-xs'>
    <p
      className={state.paused ? "text-warning" : undefined}
      data-testid='admin-airhouse-maintenance-state'
      data-state={state.paused ? "paused" : "running"}
    >
      {state.paused ? pausedLine(state) : "Not paused."}
    </p>
    {state.paused && state.reason && (
      <p className='break-words' data-testid='admin-airhouse-maintenance-reason'>
        {state.reason}
      </p>
    )}
    {state.run_requested_at && (
      <p data-testid='admin-airhouse-maintenance-run-requested'>
        Run first asked {formatTime(state.run_requested_at)}. Waiting for the next cycle.
      </p>
    )}
    <p className='text-muted-foreground' data-testid='admin-airhouse-maintenance-note'>
      {state.paused ? `${PAUSE_COPY} Resume first to run it first.` : `${PAUSE_COPY} ${RUN_COPY}`}
    </p>
  </div>
);

/** `Paused by ada@oxy.tech until 2026-12-24 18:00 UTC.` */
function pausedLine({ paused_by, paused_until }: TenantMaintenance): string {
  const by = paused_by ? ` by ${paused_by}` : "";
  const until = paused_until ? ` until ${formatTime(paused_until)}` : " until someone resumes it";
  return `Paused${by}${until}.`;
}
