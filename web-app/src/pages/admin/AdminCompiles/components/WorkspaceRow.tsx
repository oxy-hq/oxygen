import { Link } from "react-router-dom";
import { Checkbox } from "@/components/ui/shadcn/checkbox";
import { TableCell, TableRow } from "@/components/ui/shadcn/table";
import { cn } from "@/libs/shadcn/utils";
import ROUTES from "@/libs/utils/routes";
import { ADMIN_TONE } from "@/pages/admin/components/adminTone";
import { CopyableId } from "@/pages/admin/components/CopyableId";
import type { WorkspaceCompileRow } from "@/services/api/compiles";
import { compileState, STATE_LABEL, STATE_TONE } from "../compileState";
import { formatRelative } from "../utils";

/**
 * Dense one-line summary of a workspace's compile state, in the overview's table. Its
 * name opens the workspace in the browser, where the Revisions column lists its history:
 * that column replaced the row's in-place expansion, which nested a second table inside
 * this one. The checkbox feeds the "Recompile selected" batch.
 */
export const WorkspaceRow = ({
  row,
  href,
  selected,
  onToggleWorkspace
}: {
  row: WorkspaceCompileRow;
  /** Where the name leads: this workspace, selected in the browser. */
  href: string;
  selected: boolean;
  onToggleWorkspace: (id: string, shiftKey: boolean) => void;
}) => {
  const state = compileState(row);
  const tone = STATE_TONE[state];

  return (
    <TableRow
      data-state={selected ? "selected" : undefined}
      data-testid={`admin-compiles-workspace-row-${row.workspace_id}`}
    >
      <TableCell className='pl-3'>
        <Checkbox
          checked={selected}
          onClick={(e) => onToggleWorkspace(row.workspace_id, e.shiftKey)}
          aria-label='Select workspace'
        />
      </TableCell>
      <TableCell className='max-w-0'>
        <div className='flex flex-col leading-tight'>
          <Link
            to={href}
            className='truncate font-medium underline-offset-2 hover:underline'
            data-testid={`admin-compiles-workspace-open-${row.workspace_id}`}
          >
            {row.workspace_name ?? "—"}
          </Link>
          {/* The org first: four workspaces called `pokehouse-oxy` were told apart
                only by an id prefix. */}
          <span className='flex min-w-0 items-center gap-1.5'>
            {row.org_name ? (
              <span className='truncate text-muted-foreground'>{row.org_name}</span>
            ) : null}
            <CopyableId value={row.workspace_id} head={8} />
          </span>
        </div>
      </TableCell>
      <TableCell data-testid={`admin-compiles-workspace-state-${row.workspace_id}`}>
        {/* The state against the last good revision, not the current revision's own
              status: "ready" is true of a workspace serving an old revision while every
              compile since has failed. Colour only when it is wrong. */}
        <div className='flex flex-col leading-tight'>
          {/* "Up to date" is most rows on a healthy fleet: it fades, so the failing
                and behind rows are the ones that read. */}
          <span
            className={cn(
              "flex items-center gap-1.5",
              state === "ok" ? "text-muted-foreground/70" : cn("font-medium", ADMIN_TONE[tone].text)
            )}
          >
            {tone !== "muted" ? (
              <span className={cn("size-1.5 rounded-full", ADMIN_TONE[tone].dot)} aria-hidden />
            ) : null}
            {STATE_LABEL[state]}
          </span>
          {state === "failing" ? (
            <span className='text-3xs text-muted-foreground'>
              {row.last_ready_at
                ? `serving a revision from ${formatRelative(row.last_ready_at)}`
                : "no good revision yet"}
              {" · "}
              <Link
                to={`${ROUTES.ADMIN.INTERNAL_JOBS}?q=${encodeURIComponent(row.workspace_name ?? row.workspace_id)}`}
                className='underline-offset-2 hover:underline'
                data-testid={`admin-compiles-workspace-jobs-${row.workspace_id}`}
              >
                failed jobs
              </Link>
            </span>
          ) : state === "behind" ? (
            <span className='text-3xs text-muted-foreground'>newer good revision not promoted</span>
          ) : null}
        </div>
      </TableCell>
      <TableCell>
        <CopyableId value={row.current_git_sha} head={12} />
      </TableCell>
      <TableCell className='tabular-nums'>
        <span className='font-medium'>{row.revision_count}</span>
        <span className='text-muted-foreground'> total</span>
        {/* Historic failures are context, not an alarm: the State column says whether
              the workspace is failing *now*. */}
        {row.failed_count > 0 ? (
          <span className='ml-1 text-muted-foreground'>· {row.failed_count} failed</span>
        ) : null}
      </TableCell>
      <TableCell className='text-muted-foreground tabular-nums'>
        {formatRelative(row.last_ready_at)}
      </TableCell>
      <TableCell className='pr-3 text-muted-foreground tabular-nums'>
        {formatRelative(row.latest_started_at)}
      </TableCell>
    </TableRow>
  );
};
