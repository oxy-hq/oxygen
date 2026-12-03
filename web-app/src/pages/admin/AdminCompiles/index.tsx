import { CircleNotchIcon, HammerIcon } from "@phosphor-icons/react";
import { useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";

import { Button } from "@/components/ui/shadcn/button";
import { Skeleton } from "@/components/ui/shadcn/skeleton";
import { useBackfillUncompiled } from "@/hooks/api/compiles";
import queryKeys from "@/hooks/api/queryKey";
import type { WorkspaceCompileRow } from "@/services/api/compiles";
import { LiveIndicator } from "../AdminInternalJobs/components/LiveIndicator";
import { AdminAsync } from "../components/AdminAsync";
import { AdminPageBar } from "../components/AdminPageBar";
import { compilesSentence } from "./compileState";
import { compilesSummary, cutNote } from "./compilesBrowserModel";
import { CompileSearch } from "./components/CompileFilters";
import { CompilesBrowser } from "./components/CompilesBrowser";
import { RunCompileSheet } from "./components/RunCompileSheet";
import { useAdminCompiles } from "./useAdminCompiles";
import { useCompilesSelection } from "./useCompilesSelection";

/**
 * `/admin/compiles` — the operator console for the compile boundary, as a column
 * browser (`components/CompilesBrowser`): workspaces, then a workspace's revisions,
 * then the revision.
 *
 * **The frame is the column browsers' (`/admin/apps`, `/admin/oltp`), not `AdminPage`'s.**
 * A browser owns the viewport: its tiers scroll on their own and the path bar sits on the
 * bottom edge, which a padded, page-scrolling frame cannot hold. So the page is a
 * full-height column with a one-line bar; the heading is the top bar's breadcrumb. What
 * the old header held stays in that bar: the summary, the search and status filter (they
 * narrow the Workspaces column too), "Run compile", the backfill, and the 5s live poll.
 *
 * Selection, filters and view live in the URL (`?ws=`, `?rev=`, `?q=`, `?status=`,
 * `?view=`), so any workspace or revision is a link and Back walks the clicks.
 */
export default function AdminCompilesPage() {
  const qc = useQueryClient();
  const selection = useCompilesSelection();
  const c = useAdminCompiles(selection);

  return (
    <div className='flex h-[calc(100vh-3.5rem)] flex-col' data-testid='admin-compiles'>
      {/* The surface's one line, absent until there is a fleet to summarise. */}
      <AdminPageBar
        className='h-auto min-h-10 flex-wrap py-1.5'
        summary={
          <span data-testid='admin-compiles-summary'>
            {c.workspaces.data ? <SummaryLine rows={c.workspaces.data.rows} /> : null}
          </span>
        }
        data-testid='admin-compiles-bar'
      >
        <CompileSearch
          query={selection.query}
          onQueryChange={selection.setQuery}
          status={selection.status}
          onStatusChange={selection.setStatus}
        />
        <RunCompileSheet />
        <BackfillButton />
        <LiveIndicator
          updatedAt={c.workspaces.dataUpdatedAt || undefined}
          paused={c.paused}
          onTogglePaused={() => c.setPaused((p) => !p)}
          onRefresh={() => qc.invalidateQueries({ queryKey: queryKeys.compiles.all })}
          isFetching={c.workspaces.isFetching}
        />
      </AdminPageBar>

      {/* The workspace rollup is the browser's spine: its first column, and the overview's
          table. A failed read is said once, here, with a Retry. */}
      <AdminAsync
        query={c.workspaces}
        noun='compiles'
        className='p-6'
        skeleton={<Skeleton className='m-6 h-64' />}
      >
        {() => (
          <CompilesBrowser
            selection={selection}
            workspaces={c.workspaces}
            revisions={c.revisions}
            paused={c.paused}
          />
        )}
      </AdminAsync>
    </div>
  );
}

/** The bar's one line, plus where the list was cut when the server cut it. */
const SummaryLine = ({ rows }: { rows: WorkspaceCompileRow[] }) => {
  const note = cutNote(compilesSummary(rows));
  return (
    <>
      {compilesSentence(rows)}
      {note ? (
        <span className='ml-1.5 text-foreground' data-testid='admin-compiles-cut-note'>
          {note}
        </span>
      ) : null}
    </>
  );
};

/** "Compile all uncompiled": the one-time backfill for projects older than the boundary. */
const BackfillButton = () => {
  const backfill = useBackfillUncompiled();
  const onBackfill = () => {
    if (
      !window.confirm(
        "Enqueue a compile for every workspace that has never been compiled? This is the one-time backfill for projects that predate the compile boundary."
      )
    )
      return;
    backfill.mutate(undefined, {
      onSuccess: (res) =>
        toast.success(
          res.enqueued === 0
            ? "All workspaces are already compiled."
            : `Enqueued ${res.enqueued} compile${res.enqueued === 1 ? "" : "s"}.`
        ),
      onError: (e: unknown) => toast.error(e instanceof Error ? e.message : "Backfill failed")
    });
  };
  return (
    <Button
      size='sm'
      variant='outline'
      onClick={onBackfill}
      disabled={backfill.isPending}
      className='h-7 shrink-0 gap-1.5 text-xs'
      title='Enqueue a compile for every workspace never compiled'
    >
      {backfill.isPending ? (
        <CircleNotchIcon className='size-3 animate-spin' />
      ) : (
        <HammerIcon className='size-3' />
      )}
      Compile uncompiled
    </Button>
  );
};
