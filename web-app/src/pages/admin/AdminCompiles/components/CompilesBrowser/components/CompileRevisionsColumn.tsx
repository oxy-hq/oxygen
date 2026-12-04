import { Skeleton } from "@/components/ui/shadcn/skeleton";
import { AdminAsync, type AdminAsyncQuery } from "@/pages/admin/components/AdminAsync";
import type { ListCompilesResponse } from "@/services/api/compiles";
import { ColumnPane } from "../../../../AdminCustomApps/components/AppBrowser/ColumnPane";
import type { SelectHow } from "../../../../AdminCustomApps/components/AppBrowser/useColumnKeys";
import {
  type CompilesLocation,
  compilesHref,
  revisionLabel,
  revisionSignal
} from "../../../compilesBrowserModel";
import { formatRelative } from "../../../utils";
import { RowSignalTag } from "./RowSignalTag";

const WIDTH = "w-60 2xl:w-64";

/**
 * The second tier: the selected workspace's revisions, newest first, as the server ranks
 * them. A row is the commit it built and when; it ends in `failed` (toned), `current`,
 * a status still in flight, or `draft`. This column replaced the overview row's in-place
 * expansion, which drew a second table inside the first.
 *
 * Its own gate, because it is its own fetch: a failure here is about this workspace's
 * history, not the page.
 */
export const CompileRevisionsColumn = ({
  revisions,
  loc,
  onSelect,
  onLeaveColumn
}: {
  revisions: AdminAsyncQuery<ListCompilesResponse>;
  loc: CompilesLocation;
  onSelect: (id: string, how: SelectHow) => void;
  onLeaveColumn: (delta: -1 | 1) => void;
}) => (
  <AdminAsync
    query={revisions}
    noun='revisions'
    className={`${WIDTH} shrink-0 border-r p-2`}
    skeleton={
      <div className={`${WIDTH} shrink-0 space-y-1 border-r p-2`}>
        <Skeleton className='h-8' />
        <Skeleton className='h-8' />
        <Skeleton className='h-8' />
      </div>
    }
  >
    {(data) => (
      <ColumnPane
        id='revisions'
        label='Revisions'
        depth={1}
        width={WIDTH}
        testIdPrefix='admin-compiles-browser'
        selectedId={loc.revision}
        empty='No revisions for this workspace.'
        onSelect={onSelect}
        onLeaveColumn={onLeaveColumn}
        rows={data.items.map((rev) => ({
          id: rev.revision_id,
          label: revisionLabel(rev),
          href: compilesHref({ ...loc, revision: rev.revision_id }),
          children: (
            <>
              <span className='min-w-0 flex-1 truncate font-mono text-2xs'>
                {revisionLabel(rev)}
              </span>
              <span className='shrink-0 text-3xs tabular-nums opacity-60'>
                {formatRelative(rev.started_at)}
              </span>
              <RowSignalTag signal={revisionSignal(rev)} title={`Revision ${rev.status}`} />
            </>
          )
        }))}
      />
    )}
  </AdminAsync>
);
