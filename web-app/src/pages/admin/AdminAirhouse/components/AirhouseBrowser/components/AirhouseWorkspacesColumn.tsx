import { BuildingsIcon, WarehouseIcon } from "@phosphor-icons/react";
import { cn } from "@/libs/shadcn/utils";
import { AdminToneTag } from "@/pages/admin/components/AdminToneTag";
import { ColumnPane } from "../../../../AdminCustomApps/components/AppBrowser/ColumnPane";
import type { SelectHow } from "../../../../AdminCustomApps/components/AppBrowser/useColumnKeys";
import {
  type AirhouseOrg,
  airhouseHref,
  orgProblem,
  workspaceProblem,
  workspacesInOrder
} from "../../../airhouseBrowserModel";
import { ORG_ROW } from "../../../useAirhouseSelection";

/**
 * The second tier: the selected org as a whole, then each of its workspaces.
 *
 * **The org is a row, not a header**, as the OLTP browser's database is: its page holds
 * the org's slice of the triage table, one ↑ away from any workspace in it.
 *
 * A warehouse's trailing word is its problem, toned, or nothing; a workspace without a
 * warehouse is dimmed under its heading, and its page offers the one action that applies.
 */
export const AirhouseWorkspacesColumn = ({
  org,
  query,
  selectedId,
  onSelect,
  onLeaveColumn
}: {
  org: AirhouseOrg;
  query: string;
  selectedId: string;
  onSelect: (id: string, how: SelectHow) => void;
  onLeaveColumn: (delta: -1 | 1) => void;
}) => {
  const problem = orgProblem(org);
  return (
    <ColumnPane
      id='workspaces'
      label='Workspaces'
      depth={1}
      width='w-60 2xl:w-72'
      testIdPrefix='admin-airhouse-browser'
      selectedId={selectedId}
      empty='No workspaces.'
      onSelect={onSelect}
      onLeaveColumn={onLeaveColumn}
      rows={[
        {
          id: ORG_ROW,
          label: "Organization",
          href: airhouseHref(org.key, null, query),
          children: (
            <>
              <BuildingsIcon className='size-3.5 shrink-0' aria-hidden />
              <span className='min-w-0 flex-1 truncate'>Organization</span>
              {problem ? (
                <AdminToneTag problem={problem} />
              ) : (
                <span className='shrink-0 tabular-nums text-subtle-foreground'>
                  {org.workspaces.length}
                </span>
              )}
            </>
          )
        },
        ...workspacesInOrder(org).map(({ row, group }) => {
          const wsProblem = workspaceProblem(row);
          const provisioned = row.status !== "none";
          return {
            id: row.workspace_id,
            label: row.workspace_name,
            href: airhouseHref(org.key, row.workspace_id, query),
            group,
            children: (
              <>
                {provisioned ? (
                  <WarehouseIcon className='size-3.5 shrink-0' aria-label='warehouse' />
                ) : (
                  <span className='size-3.5 shrink-0' aria-hidden />
                )}
                <span
                  className={cn(
                    "min-w-0 flex-1 truncate",
                    !provisioned && "text-subtle-foreground"
                  )}
                  title={row.workspace_name}
                >
                  {row.workspace_name}
                </span>
                {wsProblem && (
                  <AdminToneTag
                    problem={wsProblem}
                    title={`${row.workspace_name}: ${wsProblem.label}`}
                  />
                )}
              </>
            )
          };
        })
      ]}
    />
  );
};
