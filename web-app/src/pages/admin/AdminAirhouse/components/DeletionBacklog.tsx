import { TrashIcon } from "@phosphor-icons/react";
import { useState } from "react";
import { ExpandableText } from "@/pages/admin/AdminAirhouseStats/components/ExpandableText";
import type { AirhouseFleet } from "@/services/api/airhouseAdmin";
import {
  backlogLabel,
  backlogNeedsAttention,
  removalState,
  summarizeBacklog,
  waitingLabel
} from "../removalsModel";

/**
 * Tenants of deleted workspaces that Airhouse still holds, under the page bar. Absent when
 * none wait (and for a caller whose grant is bounded, who is sent no backlog): a deletion
 * that finishes in a minute needs no strip. A backlog that could not be read says so, because
 * an empty strip would read as "nothing waits".
 */
export const DeletionBacklog = ({ fleet, now }: { fleet: AirhouseFleet; now: Date }) => {
  const [open, setOpen] = useState(false);

  if (fleet.removals_error) {
    return (
      <div
        className='border-border border-b px-6 py-2 text-destructive text-xs'
        role='alert'
        data-testid='admin-airhouse-removals-error'
      >
        {fleet.removals_error}
      </div>
    );
  }
  if (!fleet.removals) return null;
  const summary = summarizeBacklog(fleet.removals, now);
  const label = backlogLabel(summary);
  if (label === null) return null;

  return (
    <div className='border-border border-b px-6 py-2 text-xs' data-testid='admin-airhouse-removals'>
      <button
        type='button'
        onClick={() => setOpen((v) => !v)}
        aria-expanded={open}
        className={`inline-flex items-center gap-1 outline-none hover:underline focus-visible:ring-2 focus-visible:ring-ring/50 ${
          backlogNeedsAttention(summary) ? "text-destructive" : "text-muted-foreground"
        }`}
        data-testid='admin-airhouse-removals-toggle'
      >
        <TrashIcon className='size-3' />
        <span data-testid='admin-airhouse-removals-summary'>{label}</span>
      </button>
      {open && (
        <table
          className='mt-2 w-full table-fixed text-left'
          data-testid='admin-airhouse-removals-table'
        >
          <thead className='text-muted-foreground'>
            <tr>
              <th className='w-56 py-1 pr-4 font-normal'>Tenant</th>
              <th className='w-24 py-1 pr-4 font-normal'>Waiting</th>
              <th className='w-16 py-1 pr-4 font-normal'>Tries</th>
              <th className='py-1 font-normal'>Last error</th>
            </tr>
          </thead>
          <tbody>
            {fleet.removals.rows.map((row) => (
              <tr
                key={row.tenant_id}
                data-testid='admin-airhouse-removal'
                data-state={removalState(row)}
              >
                <td className='break-all py-1 pr-4 align-top font-mono'>{row.tenant_id}</td>
                <td className='py-1 pr-4 align-top tabular-nums'>{waitingLabel(row, now)}</td>
                <td className='py-1 pr-4 align-top tabular-nums'>{row.attempts}</td>
                <td className='py-1 text-destructive'>
                  {row.last_error ? (
                    <ExpandableText
                      text={row.last_error}
                      mono
                      data-testid='admin-airhouse-removal-error'
                    />
                  ) : (
                    "—"
                  )}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      {open && summary.partial && (
        <p className='mt-1 text-muted-foreground' data-testid='admin-airhouse-removals-partial'>
          The oldest {fleet.removals.rows.length} of {summary.total} are shown.
        </p>
      )}
    </div>
  );
};
