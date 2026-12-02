import {
  AppWindowIcon,
  DatabaseIcon,
  EyeIcon,
  EyeSlashIcon,
  FlowArrowIcon
} from "@phosphor-icons/react";
import { cn } from "@/libs/shadcn/utils";
import { ADMIN_TONE } from "@/pages/admin/components/adminTone";
import type { OltpTenantRow } from "@/services/api/oltp";
import { ColumnPane } from "../../../../AdminCustomApps/components/AppBrowser/ColumnPane";
import type { SelectHow } from "../../../../AdminCustomApps/components/AppBrowser/useColumnKeys";
import { DATABASE_ROW, oltpHref, tenantProblem } from "../../../oltpBrowserModel";

/**
 * The second tier: the selected org's database, then each writer's schema in it.
 *
 * **The database is a row, not a header.** Its status, the connection probe, the DSNs
 * and the danger zone are a page of their own; putting them first in this column makes
 * them one ↑ away from any schema, the way the custom-app browser's Overview sits above
 * its other pages.
 *
 * A schema's trailing glyph is whether the read-only analyst can read it — the fact an
 * operator scans this list for (live app state may be regulated). An eye, not a colour:
 * neither answer is wrong, so neither is toned.
 *
 * Absent, not empty, for an org with no database: there is nothing to list, and the
 * pane beside says so with the one action that applies.
 */
export const OltpSchemasColumn = ({
  row,
  query,
  selectedId,
  onSelect,
  onLeaveColumn
}: {
  row: OltpTenantRow;
  query: string;
  selectedId: string;
  onSelect: (id: string, how: SelectHow) => void;
  onLeaveColumn: (delta: -1 | 1) => void;
}) => {
  const problem = tenantProblem(row);
  return (
    <ColumnPane
      id='schemas'
      label='Schemas'
      depth={1}
      width='w-60 2xl:w-72'
      testIdPrefix='admin-oltp-browser'
      selectedId={selectedId}
      empty='No schemas.'
      onSelect={onSelect}
      onLeaveColumn={onLeaveColumn}
      rows={[
        {
          id: DATABASE_ROW,
          label: "Database",
          href: oltpHref(row.org_id, null, query),
          children: (
            <>
              <DatabaseIcon className='size-3.5 shrink-0' aria-hidden />
              <span className='min-w-0 flex-1 truncate'>Database</span>
              {problem ? (
                <span
                  className={cn(
                    "shrink-0 px-1 py-px font-medium text-xs",
                    ADMIN_TONE[problem.tone].bg,
                    ADMIN_TONE[problem.tone].text
                  )}
                >
                  {problem.label}
                  {problem.detail && <span className='sr-only'>: {problem.detail}</span>}
                </span>
              ) : (
                <span className='shrink-0 text-subtle-foreground'>{row.status}</span>
              )}
            </>
          )
        },
        ...row.schemas.map((s) => {
          const KindIcon = s.kind === "app" ? AppWindowIcon : FlowArrowIcon;
          const Seen = s.analytics_visible ? EyeIcon : EyeSlashIcon;
          return {
            id: s.schema,
            label: s.schema,
            href: oltpHref(row.org_id, s.schema, query),
            group: "Writers",
            children: (
              <>
                <KindIcon className='size-3.5 shrink-0' aria-label={s.kind} />
                <span className='min-w-0 flex-1 truncate font-mono' title={s.schema}>
                  {s.schema}
                </span>
                <Seen
                  className='size-3 shrink-0 text-subtle-foreground'
                  aria-label={s.analytics_visible ? "analytics can read" : "hidden from analytics"}
                />
              </>
            )
          };
        })
      ]}
    />
  );
};
