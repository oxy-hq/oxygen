import { Checkbox } from "@/components/ui/shadcn/checkbox";
import { Table, TableBody, TableHead, TableHeader, TableRow } from "@/components/ui/shadcn/table";
import type { useRowSelection } from "@/hooks/useRowSelection";
import type { WorkspaceCompileRow } from "@/services/api/compiles";
import { WorkspaceRow } from "./WorkspaceRow";

type Selection = ReturnType<typeof useRowSelection>;

const HEAD_CLS =
  "h-8 bg-muted/40 font-semibold text-xs text-muted-foreground uppercase tracking-eyebrow";

/**
 * Aggregated "By workspace" grid, the overview's default. Sticky header and workspace
 * select-all; workspace selection feeds "Recompile selected". A workspace's history is
 * one click away in the browser's Revisions column (`hrefFor`).
 */
export const WorkspaceTable = ({
  rows,
  selection,
  hrefFor
}: {
  rows: WorkspaceCompileRow[];
  selection: Selection;
  hrefFor: (workspaceId: string) => string;
}) => (
  <div className='overflow-hidden border border-border/60 bg-card'>
    <div className='overflow-auto'>
      <Table className='text-xs'>
        <TableHeader className='sticky top-0 z-10'>
          <TableRow className='border-border/60 hover:bg-transparent'>
            <TableHead className={`${HEAD_CLS} w-9 pl-3`}>
              <Checkbox
                checked={
                  selection.allSelected ? true : selection.someSelected ? "indeterminate" : false
                }
                onCheckedChange={selection.toggleAll}
                aria-label='Select all workspaces'
              />
            </TableHead>
            <TableHead className={`${HEAD_CLS} w-[26%]`}>Workspace</TableHead>
            <TableHead className={HEAD_CLS}>State</TableHead>
            <TableHead className={`${HEAD_CLS} w-[12%]`}>Git</TableHead>
            <TableHead className={HEAD_CLS}>Revisions</TableHead>
            <TableHead className={HEAD_CLS}>Last ready</TableHead>
            <TableHead className={`${HEAD_CLS} pr-3`}>Latest run</TableHead>
          </TableRow>
        </TableHeader>
        <TableBody>
          {rows.map((row) => (
            <WorkspaceRow
              key={row.workspace_id}
              row={row}
              href={hrefFor(row.workspace_id)}
              selected={selection.isSelected(row.workspace_id)}
              onToggleWorkspace={selection.toggle}
            />
          ))}
        </TableBody>
      </Table>
    </div>
  </div>
);
