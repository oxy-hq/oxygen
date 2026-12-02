import { StackIcon } from "@phosphor-icons/react";
import { AdminToneTag } from "@/pages/admin/components/AdminToneTag";
import type { CatalogEntry } from "@/services/api/catalog";
import { ColumnPane } from "../../../../AdminCustomApps/components/AppBrowser/ColumnPane";
import type { SelectHow } from "../../../../AdminCustomApps/components/AppBrowser/useColumnKeys";
import {
  appProblem,
  appsInOrder,
  type CatalogSummary,
  catalogHref
} from "../../../catalogBrowserModel";

/** The row that stands for the whole catalog. */
export const ALL_APPS = "__all__";

/**
 * The first tier: `All apps`, then every built-in app — the default ones Oxy installs
 * everywhere, then the ones an operator installs by hand.
 *
 * **One trailing signal per row**, the custom-app browser's rule: an app with a broken
 * install says the worst problem, toned, with a count once it is shared; a healthy app
 * says how many orgs it is in, quietly.
 */
export const CatalogAppsColumn = ({
  entries,
  summary,
  query,
  selectedId,
  onSelect,
  onLeaveColumn
}: {
  entries: readonly CatalogEntry[];
  summary: CatalogSummary;
  query: string;
  selectedId: string;
  onSelect: (id: string, how: SelectHow) => void;
  onLeaveColumn: (delta: -1 | 1) => void;
}) => (
  <ColumnPane
    id='apps'
    label='Apps'
    depth={0}
    width='w-56 2xl:w-64'
    testIdPrefix='admin-catalog-browser'
    selectedId={selectedId}
    empty={query ? "No app matches that filter." : "No app is listed yet."}
    onSelect={onSelect}
    onLeaveColumn={onLeaveColumn}
    rows={[
      {
        id: ALL_APPS,
        label: "All apps",
        href: catalogHref(null, null, query),
        children: (
          <>
            <StackIcon className='size-3.5 shrink-0' aria-hidden />
            <span className='min-w-0 flex-1 truncate'>All apps</span>
            {summary.attention > 0 ? (
              <AdminToneTag
                problem={{
                  label: String(summary.attention),
                  tone: summary.failed > 0 ? "danger" : "warn"
                }}
                title={`${summary.attention} of ${summary.installs} installs need attention`}
              />
            ) : (
              <span className='shrink-0 tabular-nums text-subtle-foreground'>{summary.apps}</span>
            )}
          </>
        )
      },
      ...appsInOrder(entries, query).map(({ entry, group }) => {
        const problem = appProblem(entry);
        return {
          id: entry.app_id,
          label: entry.name,
          href: catalogHref(entry.app_id, null, query),
          group,
          children: (
            <>
              <span className='size-3.5 shrink-0' aria-hidden />
              <span className='min-w-0 flex-1 truncate' title={`${entry.name} (${entry.slug})`}>
                {entry.name}
              </span>
              {problem ? (
                <AdminToneTag problem={problem} title={`${entry.name}: ${problem.label}`} />
              ) : (
                <span
                  className='shrink-0 tabular-nums text-subtle-foreground'
                  title={`Installed in ${entry.installs.length} org${entry.installs.length === 1 ? "" : "s"}`}
                >
                  {entry.installs.length}
                </span>
              )}
            </>
          )
        };
      })
    ]}
  />
);
