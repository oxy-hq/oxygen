import { AdminKpiStrip } from "@/pages/admin/components/AdminKpiStrip";
import type { CatalogEntry } from "@/services/api/catalog";
import { type CatalogSummary, matchesQuery } from "../../../catalogBrowserModel";
import { CatalogAppCard } from "../../CatalogAppCard";

/**
 * `All apps`: the catalog's numbers, then every app as the card the page used to be.
 *
 * **The cards are still here, and that is the point** — the custom-app browser's rule.
 * The columns answer "where is People installed, and is acme's broken?"; "which installs
 * across the catalog need a store?" is a comparison across apps, and the cards' install
 * tables answer it on one scroll.
 */
export const CatalogOverview = ({
  entries,
  summary,
  query
}: {
  entries: readonly CatalogEntry[];
  summary: CatalogSummary;
  query: string;
}) => {
  const shown = entries.filter((e) => matchesQuery(e, query));
  return (
    <div className='flex flex-col gap-5' data-testid='admin-catalog-overview'>
      <AdminKpiStrip
        data-testid='admin-catalog-kpi'
        items={[
          {
            id: "apps",
            label: "Apps",
            value: summary.apps,
            caption: `${summary.defaults} default`
          },
          {
            id: "installs",
            label: "Installs",
            value: summary.installs,
            quiet: summary.installs === 0
          },
          {
            id: "attention",
            label: "Need attention",
            value: summary.attention,
            quiet: summary.attention === 0,
            tone: summary.failed > 0 ? "danger" : summary.needsStore > 0 ? "warn" : undefined,
            caption:
              summary.attention > 0
                ? `${summary.failed} failed · ${summary.needsStore} need a store`
                : "every store ready"
          },
          {
            id: "not-installed",
            label: "Not installed",
            value: summary.notInstalled,
            quiet: true,
            caption: "orgs a default app has not reached"
          }
        ]}
      />

      {shown.length === 0 ? (
        <p
          className='px-1 py-2 text-muted-foreground text-xs'
          data-testid='admin-catalog-overview-empty'
        >
          No app matches that filter.
        </p>
      ) : (
        <div className='flex flex-col gap-4'>
          {shown.map((entry) => (
            <CatalogAppCard key={entry.app_id} entry={entry} />
          ))}
        </div>
      )}
    </div>
  );
};
