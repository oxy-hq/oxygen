import { FileTextIcon } from "@phosphor-icons/react";
import { Skeleton } from "@/components/ui/shadcn/skeleton";
import { AdminAsync, type AdminAsyncQuery } from "@/pages/admin/components/AdminAsync";
import { AdminEmptyState } from "@/pages/admin/components/AdminEmptyState";
import { RailFallbackList } from "@/pages/admin/components/RailFallbackList";
import type {
  CompileRow,
  ListCompilesResponse,
  ListWorkspaceCompilesResponse,
  WorkspaceCompileRow
} from "@/services/api/compiles";
import {
  compilesHref,
  revisionLabel,
  revisionSignal,
  WORKSPACE_LIMIT
} from "../../../compilesBrowserModel";
import type { CompilesSelection } from "../../../useCompilesSelection";
import { formatRelative } from "../../../utils";
import { CompileRevisionDetail } from "./CompileRevisionDetail";
import { CompilesOverview } from "./CompilesOverview";
import { CompileWorkspaceDetail } from "./CompileWorkspaceDetail";
import { RowSignalTag } from "./RowSignalTag";

/**
 * The working surface to the right of the tiers:
 *
 * - nothing selected → the overview (the batch table and the fleet timeline);
 * - a workspace → where it stands and its recompile;
 * - a revision → what it built, and its promote.
 *
 * A workspace the list does not hold (a filter hides it, or it is past the limit) still
 * opens: its revisions are their own fetch, so they still list, and the pane says why it
 * has no summary rather than pretending the workspace does not exist.
 */
export const CompilesDetailPane = ({
  selection,
  row,
  workspaces,
  revisions,
  history,
  paused
}: {
  selection: CompilesSelection;
  row: WorkspaceCompileRow | null;
  workspaces: AdminAsyncQuery<ListWorkspaceCompilesResponse>;
  revisions: AdminAsyncQuery<ListCompilesResponse>;
  /** The selected workspace's revisions: the Revisions column's own query. */
  history: AdminAsyncQuery<ListCompilesResponse>;
  paused: boolean;
}) => {
  if (selection.revision) {
    return (
      <CompileRevisionDetail
        key={selection.revision}
        revisionId={selection.revision}
        paused={paused}
      />
    );
  }
  if (!selection.workspace) {
    return <CompilesOverview selection={selection} workspaces={workspaces} revisions={revisions} />;
  }
  return (
    <div className='flex min-w-0 flex-col gap-6'>
      {row ? (
        <CompileWorkspaceDetail row={row} />
      ) : (
        <AdminEmptyState
          icon={FileTextIcon}
          title='This workspace is not in the list.'
          description={`The search or status filter hides it, or it is past the first ${WORKSPACE_LIMIT}. Its revisions are still listed.`}
          data-testid='admin-compiles-workspace-unlisted'
        />
      )}
      <RevisionsFallback selection={selection} history={history} />
    </div>
  );
};

/**
 * Below `lg` the Revisions column is hidden, and without this a workspace's history and
 * each revision's Promote would be unreachable there: the overview row no longer expands.
 * Gated on the history fetch like the column is, so a failed read says so (with Retry)
 * instead of reading as "Loading…" forever.
 */
const RevisionsFallback = ({
  selection,
  history
}: {
  selection: CompilesSelection;
  history: AdminAsyncQuery<ListCompilesResponse>;
}) => (
  <div className='lg:hidden'>
    <AdminAsync query={history} noun='revisions' skeleton={<Skeleton className='h-24' />}>
      {(data) => (
        <RailFallbackList
          title='Revisions'
          testId='admin-compiles-revisions-fallback'
          empty='No revisions for this workspace.'
          items={data.items.map((rev) => ({
            id: rev.revision_id,
            href: compilesHref({ ...selection, revision: rev.revision_id }),
            label: <span className='font-mono text-2xs'>{revisionLabel(rev)}</span>,
            trailing: <RevisionTrailing rev={rev} />
          }))}
        />
      )}
    </AdminAsync>
  </div>
);

const RevisionTrailing = ({ rev }: { rev: CompileRow }) => (
  <>
    <span className='shrink-0 text-3xs text-muted-foreground tabular-nums'>
      {formatRelative(rev.started_at)}
    </span>
    <RowSignalTag signal={revisionSignal(rev)} title={`Revision ${rev.status}`} />
  </>
);
