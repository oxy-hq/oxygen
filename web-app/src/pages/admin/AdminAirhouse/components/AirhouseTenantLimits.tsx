import { SlidersHorizontalIcon } from "@phosphor-icons/react";
import { useState } from "react";
import {
  airhouseErrorMessage,
  airhouseErrorStatus,
  useAirhouseLimits
} from "@/hooks/api/airhouse/useAdminAirhouse";
import type { AirhouseFleetRow } from "@/services/api/airhouseAdmin";
import { ExpandableText } from "../../AdminAirhouseStats/components/ExpandableText";
import { failureOf, formatValue, NO_ROUTE_COPY, rowsOf } from "../limitsModel";
import { EditLimitsDialog } from "./EditLimitsDialog";

const buttonClass =
  "inline-flex items-center gap-1 border px-2 py-1 text-xs outline-none transition-colors hover:bg-accent focus-visible:ring-2 focus-visible:ring-ring/50 disabled:opacity-50";

/**
 * One warehouse's query limits: what its statements run under, and whether each is the
 * tenant's own value or the server's default, with the control to change them.
 *
 * An Airhouse with no limits route is a sentence and a disabled control, not an error;
 * an Airhouse that did not answer says why and offers a retry. Neither hides the
 * control by omission: an operator who cannot see it cannot tell "not here" from "not
 * allowed".
 */
export const AirhouseTenantLimits = ({ row }: { row: AirhouseFleetRow }) => {
  const [editing, setEditing] = useState(false);
  const limits = useAirhouseLimits(row.workspace_id);
  const failure = limits.isError ? failureOf(airhouseErrorStatus(limits.error)) : null;

  return (
    <section
      className='flex min-w-0 flex-col gap-2 border-t pt-3'
      data-testid='admin-airhouse-limits'
    >
      <div className='flex items-center justify-between gap-2'>
        <h3 className='font-semibold text-xs text-muted-foreground uppercase tracking-eyebrow'>
          Query limits
        </h3>
        <button
          type='button'
          onClick={() => setEditing(true)}
          disabled={!limits.data}
          className={buttonClass}
          data-testid='admin-airhouse-limits-edit'
        >
          <SlidersHorizontalIcon className='size-3' />
          Edit limits
        </button>
      </div>

      {limits.isPending && (
        <p className='text-muted-foreground text-xs' data-testid='admin-airhouse-limits-loading'>
          Reading limits…
        </p>
      )}

      {failure === "no-route" && (
        <p className='text-muted-foreground text-xs' data-testid='admin-airhouse-limits-no-route'>
          {NO_ROUTE_COPY}
        </p>
      )}

      {limits.isError && failure !== "no-route" && (
        <div
          className='flex flex-col gap-1 text-destructive'
          role='alert'
          data-testid='admin-airhouse-limits-error'
          data-failure={failure}
        >
          <ExpandableText
            text={airhouseErrorMessage(limits.error, "Could not read the limits.")}
            data-testid='admin-airhouse-limits-error-text'
          />
          <div>
            <button
              type='button'
              onClick={() => void limits.refetch()}
              disabled={limits.isFetching}
              className={buttonClass}
              data-testid='admin-airhouse-limits-retry'
            >
              Try again
            </button>
          </div>
        </div>
      )}

      {limits.data && (
        <dl className='grid grid-cols-1 gap-x-6 gap-y-1 text-xs md:grid-cols-3'>
          {rowsOf(limits.data).map(({ spec, effective, source }) => (
            <div
              key={spec.key}
              className='flex min-w-0 flex-col gap-0.5'
              data-testid={`admin-airhouse-limit-${spec.key}`}
              data-source={source}
            >
              <dt className='text-muted-foreground'>{spec.label}</dt>
              <dd className='flex flex-wrap items-baseline gap-x-2'>
                <span className='tabular-nums'>{formatValue(effective, spec.unit)}</span>
                <span
                  className={source === "override" ? "text-warning" : "text-muted-foreground"}
                  data-testid={`admin-airhouse-limit-${spec.key}-source`}
                >
                  {source === "override" ? "override" : "default"}
                </span>
              </dd>
            </div>
          ))}
        </dl>
      )}

      {editing && limits.data && (
        <EditLimitsDialog
          workspaceId={row.workspace_id}
          workspaceName={row.workspace_name}
          limits={limits.data}
          onClose={() => setEditing(false)}
        />
      )}
    </section>
  );
};
