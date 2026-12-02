import { StackIcon } from "@phosphor-icons/react";
import type { WorkspaceCompileRow } from "@/services/api/compiles";
import { ColumnPane } from "../../../../AdminCustomApps/components/AppBrowser/ColumnPane";
import type { SelectHow } from "../../../../AdminCustomApps/components/AppBrowser/useColumnKeys";
import { AdminToneTag } from "../../../../components/AdminToneTag";
import {
  type CompilesLocation,
  type CompilesSummary,
  compilesHref,
  repeatedNames,
  workspaceCount,
  workspaceLabel,
  workspaceSignal,
  workspacesInOrder
} from "../../../compilesBrowserModel";
import { RowSignalTag } from "./RowSignalTag";

/** The row that stands for the whole fleet. */
export const ALL_WORKSPACES = "__all__";

/**
 * The first tier: `All workspaces`, then every workspace the search and status filter
 * leave, alphabetical. Each row ends in one signal: a toned word when it is failing or
 * behind, otherwise a quiet word or its revision count. The org follows the name, dimmed,
 * only where the name repeats (`repeatedNames`); every other row says it on hover.
 */
export const CompileWorkspacesColumn = ({
  rows,
  summary,
  loc,
  onSelect,
  onLeaveColumn
}: {
  rows: readonly WorkspaceCompileRow[];
  summary: CompilesSummary;
  loc: CompilesLocation;
  onSelect: (id: string, how: SelectHow) => void;
  onLeaveColumn: (delta: -1 | 1) => void;
}) => {
  const repeated = repeatedNames(rows);
  return (
    <ColumnPane
      id='workspaces'
      label='Workspaces'
      depth={0}
      width='w-64 2xl:w-72'
      testIdPrefix='admin-compiles-browser'
      selectedId={loc.workspace ?? ALL_WORKSPACES}
      empty={loc.query || loc.status ? "No workspace matches that filter." : "No workspaces yet."}
      onSelect={onSelect}
      onLeaveColumn={onLeaveColumn}
      rows={[
        {
          id: ALL_WORKSPACES,
          label: "All workspaces",
          href: compilesHref({ ...loc, workspace: null, revision: null }),
          children: (
            <>
              <StackIcon className='size-3.5 shrink-0' aria-hidden />
              <span className='min-w-0 flex-1 truncate'>All workspaces</span>
              {summary.attention > 0 ? (
                <AdminToneTag
                  problem={{ label: String(summary.attention), tone: "danger" }}
                  title={`${summary.failing} failing, ${summary.behind} behind, of ${workspaceCount(summary)}`}
                />
              ) : (
                <span className='shrink-0 tabular-nums opacity-60'>{workspaceCount(summary)}</span>
              )}
            </>
          )
        },
        ...workspacesInOrder(rows).map((row) => ({
          id: row.workspace_id,
          label: workspaceLabel(row),
          href: compilesHref({ ...loc, workspace: row.workspace_id, revision: null }),
          children: (
            <WorkspaceCell row={row} showOrg={repeated.has(workspaceLabel(row).toLowerCase())} />
          )
        }))
      ]}
    />
  );
};

const WorkspaceCell = ({ row, showOrg }: { row: WorkspaceCompileRow; showOrg: boolean }) => (
  <>
    {/* An empty glyph slot keeps names aligned with `All workspaces`, whose icon is then
        the one thing here that says the row is not a workspace. */}
    <span className='size-3.5 shrink-0' aria-hidden />
    <span className='flex min-w-0 flex-1 items-baseline gap-1.5' title={row.org_name ?? undefined}>
      <span className='truncate'>{workspaceLabel(row)}</span>
      {showOrg && row.org_name ? (
        <span className='min-w-0 shrink truncate text-3xs opacity-60'>{row.org_name}</span>
      ) : null}
    </span>
    <RowSignalTag signal={workspaceSignal(row)} title={`${workspaceLabel(row)}: compile state`} />
  </>
);
