import { FileTextIcon } from "@phosphor-icons/react";
import { useMemo } from "react";
import { Skeleton } from "@/components/ui/shadcn/skeleton";
import { useRowSelection } from "@/hooks/useRowSelection";
import { AdminAsync, type AdminAsyncQuery } from "@/pages/admin/components/AdminAsync";
import { AdminEmptyState } from "@/pages/admin/components/AdminEmptyState";
import type { ListCompilesResponse, ListWorkspaceCompilesResponse } from "@/services/api/compiles";
import { compilesHref, compilesSummary, workspaceCount } from "../../../compilesBrowserModel";
import type { CompilesSelection } from "../../../useCompilesSelection";
import { BulkActionBar } from "../../BulkActionBar";
import { CompileViewToggle } from "../../CompileFilters";
import { RevisionTable } from "../../RevisionTable";
import { WorkspaceTable } from "../../WorkspaceTable";

/**
 * The pane with nothing selected: the page as it was, minus the in-place expansion.
 *
 * **It stays a table, on purpose.** Recompiling a set of workspaces and promoting a set
 * of revisions are batch jobs, and a batch is chosen by comparing rows side by side —
 * state, served commit, last ready, latest run — which a column of one-line rows cannot
 * show. So the browser answers "what is this one workspace's history?" and this answers
 * "which of them need a recompile?". The flat "All revisions" timeline stays here too:
 * it is the fleet's compiles in time order, which no single workspace's column holds.
 */
/** The flat list counts nothing: it states the newest page, and "+" when older
 *  revisions exist past it (the server's `rel="next"`). */
function revisionsLabel(data: ListCompilesResponse | undefined): string {
  if (!data) return "";
  return `${data.items.length}${data.next ? "+" : ""} recent`;
}

function workspacesLabel(data: ListWorkspaceCompilesResponse | undefined): string {
  if (!data) return "";
  return `${workspaceCount(compilesSummary(data.rows))} workspaces`;
}

export const CompilesOverview = ({
  selection,
  workspaces,
  revisions
}: {
  selection: CompilesSelection;
  workspaces: AdminAsyncQuery<ListWorkspaceCompilesResponse>;
  revisions: AdminAsyncQuery<ListCompilesResponse>;
}) => {
  const wsSelection = useRowSelection(
    useMemo(() => (workspaces.data?.rows ?? []).map((r) => r.workspace_id), [workspaces.data])
  );
  const revSelection = useRowSelection(
    useMemo(() => (revisions.data?.items ?? []).map((r) => r.revision_id), [revisions.data])
  );
  const isFlat = selection.view === "revisions";

  // Flip the view and drop both selections in the same gesture, so the bulk bar can't
  // carry stale ids across views.
  const onViewChange = (next: typeof selection.view) => {
    wsSelection.clear();
    revSelection.clear();
    selection.setView(next);
  };
  const bulk = isFlat ? revSelection : wsSelection;
  const hrefFor = (id: string) => compilesHref({ ...selection, workspace: id, revision: null });

  return (
    // `pb-16`: the bulk bar is `fixed bottom-4` and would cover the last row.
    <section className='space-y-3 pb-16' data-testid='admin-compiles-results'>
      <CompileViewToggle
        view={selection.view}
        onViewChange={onViewChange}
        totalLabel={isFlat ? revisionsLabel(revisions.data) : workspacesLabel(workspaces.data)}
      />
      {isFlat ? (
        <AdminAsync
          query={revisions}
          noun='compiles'
          skeleton={<Skeleton className='h-40 w-full' />}
          isEmpty={(d) => d.items.length === 0}
          empty={<AdminEmptyState icon={FileTextIcon} title='No revisions yet.' size='inline' />}
        >
          {(d) => <RevisionTable rows={d.items} selection={revSelection} />}
        </AdminAsync>
      ) : (
        <AdminAsync
          query={workspaces}
          noun='compiles'
          skeleton={<Skeleton className='h-40 w-full' />}
          isEmpty={(d) => d.rows.length === 0}
          empty={
            <AdminEmptyState
              icon={FileTextIcon}
              title='No workspaces have compiled yet.'
              description='Run a compile or backfill to populate this view.'
            />
          }
        >
          {(d) => <WorkspaceTable rows={d.rows} selection={wsSelection} hrefFor={hrefFor} />}
        </AdminAsync>
      )}
      <BulkActionBar
        mode={isFlat ? "revisions" : "workspace"}
        selectedIds={bulk.selectedIds}
        onClear={bulk.clear}
      />
    </section>
  );
};
