import { StackIcon } from "@phosphor-icons/react";
import { cn } from "@/libs/shadcn/utils";
import { AdminToneTag } from "@/pages/admin/components/AdminToneTag";
import type { AirhouseFleetRow } from "@/services/api/airhouseAdmin";
import { ColumnPane } from "../../../../AdminCustomApps/components/AppBrowser/ColumnPane";
import type { SelectHow } from "../../../../AdminCustomApps/components/AppBrowser/useColumnKeys";
import {
  type AirhouseSummary,
  airhouseHref,
  orgProblem,
  orgsInOrder
} from "../../../airhouseBrowserModel";

/** The row that stands for the whole fleet. */
export const ALL_WAREHOUSES = "__all__";

/**
 * The first tier: `All warehouses`, then every org — the ones with a warehouse, then the
 * ones without, under their own heading.
 *
 * **One trailing signal per row**, the custom-app browser's rule: an org with a broken
 * warehouse says the worst problem in a word, toned; a healthy one says how many
 * warehouses it has, quietly; an org with none says nothing, because its heading did.
 */
export const AirhouseOrgsColumn = ({
  rows,
  summary,
  query,
  selectedId,
  onSelect,
  onLeaveColumn
}: {
  rows: readonly AirhouseFleetRow[];
  summary: AirhouseSummary;
  query: string;
  selectedId: string;
  onSelect: (id: string, how: SelectHow) => void;
  onLeaveColumn: (delta: -1 | 1) => void;
}) => (
  <ColumnPane
    id='orgs'
    label='Organizations'
    depth={0}
    width='w-56 2xl:w-64'
    testIdPrefix='admin-airhouse-browser'
    selectedId={selectedId}
    empty={query ? "No organization matches that filter." : "No workspaces yet."}
    onSelect={onSelect}
    onLeaveColumn={onLeaveColumn}
    rows={[
      {
        id: ALL_WAREHOUSES,
        label: "All warehouses",
        href: airhouseHref(null, null, query),
        children: (
          <>
            <StackIcon className='size-3.5 shrink-0' aria-hidden />
            <span className='min-w-0 flex-1 truncate'>All warehouses</span>
            {summary.attention > 0 ? (
              <AdminToneTag
                problem={{
                  label: String(summary.attention),
                  tone: summary.broken > 0 ? "danger" : "warn"
                }}
                title={`${summary.attention} of ${summary.provisioned} warehouses need attention`}
              />
            ) : (
              <span className='shrink-0 tabular-nums text-subtle-foreground'>
                {summary.provisioned}
              </span>
            )}
          </>
        )
      },
      ...orgsInOrder(rows, query).map(({ org, group }) => {
        const problem = orgProblem(org);
        const provisioned = org.provisioned > 0;
        return {
          id: org.key,
          label: org.name,
          href: airhouseHref(org.key, null, query),
          group,
          children: (
            <>
              {/* An empty glyph slot keeps names aligned with `All warehouses`, whose
                  icon is then the one thing here that says "this row is not an org". */}
              <span className='size-3.5 shrink-0' aria-hidden />
              <span
                className={cn("min-w-0 flex-1 truncate", !provisioned && "text-subtle-foreground")}
                title={org.name}
              >
                {org.name}
              </span>
              {problem ? (
                <AdminToneTag problem={problem} title={`${org.name}: ${problem.label}`} />
              ) : provisioned ? (
                <span
                  className='shrink-0 tabular-nums text-subtle-foreground'
                  title={`${org.provisioned} warehouse${org.provisioned === 1 ? "" : "s"}`}
                >
                  {org.provisioned}
                </span>
              ) : null}
            </>
          )
        };
      })
    ]}
  />
);
