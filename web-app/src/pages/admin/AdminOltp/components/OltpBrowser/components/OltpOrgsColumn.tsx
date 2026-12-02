import { StackIcon } from "@phosphor-icons/react";
import { cn } from "@/libs/shadcn/utils";
import { ADMIN_TONE } from "@/pages/admin/components/adminTone";
import type { OltpTenantRow } from "@/services/api/oltp";
import { ColumnPane } from "../../../../AdminCustomApps/components/AppBrowser/ColumnPane";
import type { SelectHow } from "../../../../AdminCustomApps/components/AppBrowser/useColumnKeys";
import {
  type FleetSummary,
  oltpHref,
  orgsInOrder,
  type TenantProblem,
  tenantProblem
} from "../../../oltpBrowserModel";

/** The row that stands for the whole fleet. */
export const ALL_DATABASES = "__all__";

/**
 * The first tier: `All databases`, then every org — the ones with a database, then the
 * ones without, under their own heading.
 *
 * **One trailing signal per row, the custom-app browser's rule.** A tenant with a problem
 * says the worst one in a word, toned; a healthy tenant says how many schemas it holds,
 * quietly; an org with no database says nothing, because its group heading already did.
 * The exact state and everything else is one tier to the right.
 */
export const OltpOrgsColumn = ({
  rows,
  summary,
  query,
  selectedId,
  onSelect,
  onLeaveColumn
}: {
  rows: readonly OltpTenantRow[];
  summary: FleetSummary;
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
    testIdPrefix='admin-oltp-browser'
    selectedId={selectedId}
    empty={query ? "No organization matches that filter." : "No organizations yet."}
    onSelect={onSelect}
    onLeaveColumn={onLeaveColumn}
    rows={[
      {
        id: ALL_DATABASES,
        label: "All databases",
        href: oltpHref(null, null, query),
        children: (
          <>
            <StackIcon className='size-3.5 shrink-0' aria-hidden />
            <span className='min-w-0 flex-1 truncate'>All databases</span>
            {summary.attention > 0 ? (
              <Tag
                problem={{ label: String(summary.attention), tone: "danger" }}
                title={`${summary.attention} of ${summary.provisioned} databases need attention`}
              />
            ) : (
              <span className='shrink-0 tabular-nums text-subtle-foreground'>
                {summary.provisioned}
              </span>
            )}
          </>
        )
      },
      ...orgsInOrder(rows, query).map(({ row, group }) => {
        const problem = tenantProblem(row);
        const provisioned = row.status !== "none";
        return {
          id: row.org_id,
          label: row.org_name,
          href: oltpHref(row.org_id, null, query),
          group,
          children: (
            <>
              {/* An empty glyph slot keeps names aligned with `All databases`, whose icon
                  is then the one thing here that means something: this row is not an org. */}
              <span className='size-3.5 shrink-0' aria-hidden />
              <span
                className={cn("min-w-0 flex-1 truncate", !provisioned && "text-subtle-foreground")}
                title={row.org_name}
              >
                {row.org_name}
              </span>
              {problem ? (
                <Tag
                  problem={problem}
                  title={`${row.org_name}: ${problem.detail ?? problem.label}`}
                />
              ) : provisioned ? (
                <span
                  className='shrink-0 tabular-nums text-subtle-foreground'
                  title={`${row.schemas.length} schema${row.schemas.length === 1 ? "" : "s"}`}
                >
                  {row.schemas.length}
                </span>
              ) : null}
            </>
          )
        };
      })
    ]}
  />
);

const Tag = ({ problem, title }: { problem: TenantProblem; title: string }) => {
  const tone = ADMIN_TONE[problem.tone];
  return (
    <span
      className={cn("shrink-0 px-1 py-px font-medium text-xs tabular-nums", tone.bg, tone.text)}
      title={title}
    >
      {problem.label}
      {/* The word is a status chip, read on its own by a screen reader; say what it means. */}
      {problem.detail && <span className='sr-only'>: {problem.detail}</span>}
    </span>
  );
};
