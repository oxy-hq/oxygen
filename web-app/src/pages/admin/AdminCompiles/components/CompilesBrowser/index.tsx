import { useMemo } from "react";
import { useWorkspaceRevisions } from "@/hooks/api/compiles";
import type { AdminAsyncQuery } from "@/pages/admin/components/AdminAsync";
import type {
  ListCompilesResponse,
  ListWorkspaceCompilesResponse,
  WorkspaceCompileRow
} from "@/services/api/compiles";
import { PathBar } from "../../../AdminCustomApps/components/AppBrowser/PathBar";
import { useRailFocus } from "../../../AdminCustomApps/components/AppBrowser/useRailFocus";
import { compilesPath, compilesSummary } from "../../compilesBrowserModel";
import type { CompilesSelection } from "../../useCompilesSelection";
import { CompileRevisionsColumn } from "./components/CompileRevisionsColumn";
import { CompilesDetailPane } from "./components/CompilesDetailPane";
import { ALL_WORKSPACES, CompileWorkspacesColumn } from "./components/CompileWorkspacesColumn";

const NO_ROWS: readonly WorkspaceCompileRow[] = [];

/**
 * `/admin/compiles` as a column browser, the shape `/admin/apps` has: workspaces, then
 * the selected workspace's revisions, then whatever you selected.
 *
 * Reading one workspace's history used to mean expanding its row into a table nested in
 * the table, and reading one revision meant a Sheet over both. Here each tier stays on
 * screen, and the keys are the custom-app browser's (`useColumnKeys`): ↑↓ select, → and
 * ← move between tiers, type-ahead finds a workspace by name.
 *
 * It reuses that browser's `ColumnPane`, `PathBar` and `useRailFocus` rather than copying
 * them. **Below `lg` the tiers do not render**, as on `/admin/apps`: the pane alone, with
 * the path bar as the way back up. The overview's names open a workspace, and the
 * workspace pane lists its revisions there (`RailFallbackList`), so every tier is still
 * reachable at any width.
 */
export const CompilesBrowser = ({
  selection,
  workspaces,
  revisions,
  paused
}: {
  selection: CompilesSelection;
  workspaces: AdminAsyncQuery<ListWorkspaceCompilesResponse>;
  revisions: AdminAsyncQuery<ListCompilesResponse>;
  paused: boolean;
}) => {
  const rows: readonly WorkspaceCompileRow[] = workspaces.data?.rows ?? NO_ROWS;
  const summary = useMemo(() => compilesSummary(rows), [rows]);
  const row = rows.find((r) => r.workspace_id === selection.workspace) ?? null;
  // The same query key the column reads, so the path bar's label costs no request.
  const history = useWorkspaceRevisions(selection.workspace ?? "", {
    enabled: Boolean(selection.workspace),
    paused
  });
  const rev = history.data?.items.find((r) => r.revision_id === selection.revision) ?? null;

  const depths = useMemo(() => (selection.workspace ? [0, 1] : [0]), [selection.workspace]);
  const { railRef, moveFocus } = useRailFocus(depths);

  return (
    <div className='flex min-h-0 flex-1 flex-col' data-testid='admin-compiles-browser'>
      <div className='flex min-h-0 flex-1'>
        <div
          ref={railRef}
          className='flex min-h-0 min-w-0 shrink-0 overflow-x-auto max-lg:hidden'
          data-testid='admin-compiles-browser-rail'
        >
          <CompileWorkspacesColumn
            rows={rows}
            summary={summary}
            loc={selection}
            onSelect={(id, how) =>
              selection.selectWorkspace(id === ALL_WORKSPACES ? null : id, how)
            }
            onLeaveColumn={(delta) => moveFocus(0, delta)}
          />
          {selection.workspace ? (
            <CompileRevisionsColumn
              revisions={history}
              loc={selection}
              onSelect={selection.selectRevision}
              onLeaveColumn={(delta) => moveFocus(1, delta)}
            />
          ) : null}
        </div>

        <div
          className='min-h-0 min-w-0 flex-1 overflow-y-auto p-6'
          data-testid='admin-compiles-pane'
        >
          <CompilesDetailPane
            selection={selection}
            row={row}
            workspaces={workspaces}
            revisions={revisions}
            history={history}
            paused={paused}
          />
        </div>
      </div>

      <div className='flex shrink-0 items-center border-t'>
        <PathBar
          segments={compilesPath(selection, row, rev)}
          testId='admin-compiles-browser-path'
        />
      </div>
    </div>
  );
};
