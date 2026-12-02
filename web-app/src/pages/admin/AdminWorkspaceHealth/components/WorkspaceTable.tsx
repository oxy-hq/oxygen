import { Link } from "react-router-dom";
import { Table, TableBody, TableCell, TableHeader, TableRow } from "@/components/ui/shadcn/table";
import { timeAgo } from "@/libs/utils/date";
import ROUTES from "@/libs/utils/routes";
import { AdminStatusPill } from "@/pages/admin/components/AdminStatusPill";
import {
  ADMIN_HEADER_ROW_CLASS,
  ADMIN_ROW_CLASS,
  AdminTh
} from "@/pages/admin/components/AdminTable";
import {
  healthFreshness,
  healthPill,
  notCheckedSince,
  STALE_WHY_LABEL,
  STALE_WHY_SHORT,
  shortDate
} from "@/pages/admin/components/workspaceHealthTone";
import type { WorkspaceHealthEntry } from "@/services/api/workspaceHealth";
import { ClampedReason } from "./ClampedReason";

/**
 * The original per-workspace rollup, kept because "is *this* workspace ok?" is a real
 * question the cause view answers only indirectly — and because an operator who has the
 * old orientation in their fingers should not have to relearn the page to get an answer
 * they used to get.
 *
 * Two changes: a reason is clamped to two lines and opens on a click (`ClampedReason`)
 * instead of running off the right edge, and a verdict older than three of its own check
 * intervals reads **Stale**, with the verdict it last had beneath — a frozen "healthy"
 * is not a healthy workspace.
 */
export const WorkspaceTable = ({ workspaces }: { workspaces: WorkspaceHealthEntry[] }) => (
  <div className='overflow-hidden border border-border/60'>
    <Table>
      <TableHeader>
        <TableRow className={ADMIN_HEADER_ROW_CLASS}>
          <AdminTh>Workspace</AdminTh>
          <AdminTh>Status</AdminTh>
          <AdminTh>Reasons</AdminTh>
          <AdminTh align='right'>Last checked</AdminTh>
        </TableRow>
      </TableHeader>
      <TableBody>
        {workspaces.map((ws) => {
          const freshness = healthFreshness(ws);
          // One rule for every surface: an opted-out row is muted "opted out", a stale
          // one the platform owes is amber "stale", a current one is its own verdict.
          const pill = healthPill(ws);
          return (
            <TableRow
              key={ws.workspace_id}
              className={ADMIN_ROW_CLASS}
              data-testid='workspace-health-row'
              data-status={ws.status}
              data-stale={freshness.stale ? freshness.why : undefined}
            >
              {/* Wide enough for an id on one line; past that it wraps, so the id drops
                  under the org rather than pushing the reasons off the edge. */}
              <TableCell className='min-w-64 whitespace-normal align-top'>
                <Link
                  to={`${ROUTES.ADMIN.WORKSPACE_DETAIL(ws.workspace_id)}?tab=health`}
                  className='group block'
                >
                  <span className='font-medium text-xs group-hover:underline'>
                    {ws.workspace_name ?? "Unknown workspace"}
                  </span>
                  <span className='block text-muted-foreground text-xs'>
                    {ws.org_name ? `${ws.org_name} · ` : ""}
                    <span className='font-mono text-3xs'>{ws.workspace_id}</span>
                  </span>
                </Link>
              </TableCell>
              <TableCell className='align-top'>
                <AdminStatusPill
                  tone={pill.tone}
                  label={pill.label}
                  data-testid='workspace-health-status-badge'
                />
                {freshness.stale ? (
                  <>
                    <span
                      className='mt-1 block text-muted-foreground text-xs'
                      data-testid='workspace-health-stale-detail'
                      title={`${notCheckedSince(freshness)}: ${STALE_WHY_LABEL[freshness.why]}`}
                    >
                      was {ws.status} · {shortDate(freshness.checkedAt)}
                      <span className='block'>{STALE_WHY_SHORT[freshness.why]}</span>
                    </span>
                  </>
                ) : null}
              </TableCell>
              <TableCell className='whitespace-normal align-top'>
                {ws.reasons.length === 0 ? (
                  <span className='text-muted-foreground/60'>—</span>
                ) : (
                  <ul className='list-none space-y-1'>
                    {ws.reasons.map((reason) => (
                      <li key={reason}>
                        <ClampedReason reason={reason} />
                      </li>
                    ))}
                  </ul>
                )}
              </TableCell>
              <TableCell className='text-right align-top text-muted-foreground text-xs tabular-nums'>
                {ws.checked_at ? (
                  <span title={new Date(ws.checked_at).toLocaleString()}>
                    {timeAgo(ws.checked_at)}
                  </span>
                ) : (
                  <span className='text-muted-foreground/50'>—</span>
                )}
              </TableCell>
            </TableRow>
          );
        })}
      </TableBody>
    </Table>
  </div>
);
