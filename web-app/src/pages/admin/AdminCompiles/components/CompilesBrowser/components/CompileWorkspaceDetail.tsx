import { ArrowSquareOutIcon, CircleNotchIcon, HammerIcon } from "@phosphor-icons/react";
import { Link } from "react-router-dom";
import { toast } from "sonner";
import { Button } from "@/components/ui/shadcn/button";
import { useRunCompileNow } from "@/hooks/api/compiles";
import { cn } from "@/libs/shadcn/utils";
import ROUTES from "@/libs/utils/routes";
import { ADMIN_TONE } from "@/pages/admin/components/adminTone";
import { CopyableId } from "@/pages/admin/components/CopyableId";
import type { WorkspaceCompileRow } from "@/services/api/compiles";
import { compileState, STATE_LABEL, STATE_TONE } from "../../../compileState";
import { formatRelative } from "../../../utils";
import { StatusBadge } from "../../StatusBadge";
import { DetailFacts } from "./DetailFacts";

/**
 * A workspace with no revision selected: where it stands, what it serves, and the one
 * action that belongs to a single workspace — recompile it. Its history is the column to
 * the left; a revision opens to the right of that.
 */
export const CompileWorkspaceDetail = ({ row }: { row: WorkspaceCompileRow }) => {
  const run = useRunCompileNow();
  const state = compileState(row);
  const tone = ADMIN_TONE[STATE_TONE[state]];
  const name = row.workspace_name ?? row.workspace_id;

  const recompile = () =>
    run.mutate(
      { workspace_id: row.workspace_id, promote: true },
      {
        onSuccess: () => toast.success(`Compile enqueued for ${name}.`),
        onError: (e: unknown) => toast.error(e instanceof Error ? e.message : "Recompile failed")
      }
    );

  return (
    <div className='flex min-w-0 flex-col gap-4' data-testid='admin-compiles-workspace-detail'>
      <header className='flex items-start justify-between gap-3'>
        <div className='min-w-0'>
          <h2 className='truncate font-semibold text-md'>{name}</h2>
          <p className='truncate text-muted-foreground text-xs'>{row.org_name ?? "No org"}</p>
        </div>
        <Button
          size='sm'
          variant='outline'
          className='h-7 shrink-0 gap-1.5 text-xs'
          onClick={recompile}
          disabled={run.isPending}
          title='Enqueue a promoting compile of the default branch'
          data-testid='admin-compiles-workspace-recompile'
        >
          {run.isPending ? (
            <CircleNotchIcon className='size-3 animate-spin' />
          ) : (
            <HammerIcon className='size-3' />
          )}
          Recompile
        </Button>
      </header>

      <DetailFacts
        testId='admin-compiles-workspace-facts'
        facts={[
          {
            label: "State",
            value: (
              <span className={cn("font-medium", state !== "ok" && tone.text)}>
                {STATE_LABEL[state]}
              </span>
            )
          },
          { label: "Serving", value: <CopyableId value={row.current_git_sha} head={12} /> },
          { label: "Current revision", value: <CopyableId value={row.current_revision_id} /> },
          { label: "Last ready", value: formatRelative(row.last_ready_at) },
          {
            label: "Latest run",
            value: (
              <span className='flex items-center gap-1.5'>
                <StatusBadge status={row.latest_status} />
                {formatRelative(row.latest_started_at)}
              </span>
            )
          },
          {
            label: "Revisions",
            value: `${row.revision_count} · ${row.ready_count} ready · ${row.failed_count} failed`
          },
          { label: "Workspace id", value: <CopyableId value={row.workspace_id} /> }
        ]}
      />

      {row.latest_attempt_failed_at ? (
        // A compile refused before it wrote a revision has no revision to open, so its
        // error is printed here, whole: it is why this workspace reads Failing.
        <section className='space-y-1' data-testid='admin-compiles-workspace-attempt-failed'>
          <p className={cn("font-medium text-xs", ADMIN_TONE.danger.text)}>
            Latest compile failed {formatRelative(row.latest_attempt_failed_at)}
          </p>
          {row.latest_attempt_error ? (
            <p className='whitespace-pre-wrap break-words font-mono text-muted-foreground text-xs leading-relaxed'>
              {row.latest_attempt_error}
            </p>
          ) : null}
        </section>
      ) : null}

      <nav className='flex flex-wrap gap-4 text-xs'>
        <PaneLink to={ROUTES.ADMIN.WORKSPACE_DETAIL(row.workspace_id)} testId='workspace'>
          Workspace
        </PaneLink>
        <PaneLink
          to={`${ROUTES.ADMIN.INTERNAL_JOBS}?q=${encodeURIComponent(row.workspace_name ?? row.workspace_id)}`}
          testId='jobs'
        >
          Failed jobs
        </PaneLink>
      </nav>
    </div>
  );
};

const PaneLink = ({ to, testId, children }: { to: string; testId: string; children: string }) => (
  <Link
    to={to}
    className='inline-flex items-center gap-1 text-muted-foreground hover:text-foreground hover:underline'
    data-testid={`admin-compiles-workspace-link-${testId}`}
  >
    {children}
    <ArrowSquareOutIcon className='size-3' aria-hidden />
  </Link>
);
