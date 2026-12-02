import { AdminKpiStrip } from "@/pages/admin/components/AdminKpiStrip";
import { AdminSectionLabel } from "@/pages/admin/components/AdminSectionLabel";
import type { OltpTenantRow } from "@/services/api/oltp";
import type { SelectHow } from "../../../../AdminCustomApps/components/AppBrowser/useColumnKeys";
import { type FleetSummary, isProvisioned, matchesQuery } from "../../../oltpBrowserModel";
import { OltpFleetRow } from "../../OltpFleetRow";
import { OltpUnprovisionedRow } from "../../OltpUnprovisionedRow";

/**
 * `All databases`: the fleet's numbers, then every tenant as a row.
 *
 * **The list is still here, and that is the point** — the custom-app browser's rule. The
 * columns answer "where is acme's database?"; "which tenants are behind, and what is in
 * each?" is a comparison across rows, and the row with its database name, provider and
 * schema chips answers it better than a column can. A row selects its org in the columns.
 */
export const OltpFleetOverview = ({
  rows,
  summary,
  query,
  onSelectOrg
}: {
  rows: readonly OltpTenantRow[];
  summary: FleetSummary;
  query: string;
  onSelectOrg: (orgId: string, how: SelectHow) => void;
}) => {
  const live = rows.filter((r) => isProvisioned(r) && matchesQuery(r, query));
  const empty = rows.filter((r) => !isProvisioned(r) && matchesQuery(r, query));

  return (
    <div className='flex flex-col gap-5' data-testid='admin-oltp-overview'>
      <AdminKpiStrip
        data-testid='admin-oltp-kpi'
        items={[
          {
            id: "provisioned",
            label: "Databases",
            value: summary.provisioned,
            caption: `of ${summary.total} organizations`
          },
          { id: "schemas", label: "Schemas", value: summary.schemaCount, quiet: true },
          {
            id: "attention",
            label: "Need attention",
            value: summary.attention,
            quiet: summary.attention === 0,
            tone: summary.attention > 0 ? "danger" : undefined,
            caption: summary.attention > 0 ? "failed, drifted or no analyst" : "all serving"
          },
          {
            id: "unprovisioned",
            label: "No database",
            value: summary.unprovisioned,
            quiet: true
          }
        ]}
      />

      <div className='flex flex-col gap-2' data-testid='admin-oltp-provisioned'>
        <AdminSectionLabel trailing={String(live.length)}>Provisioned</AdminSectionLabel>
        {live.length === 0 ? (
          <p
            className='px-1 py-2 text-muted-foreground text-xs'
            data-testid='admin-oltp-provisioned-empty'
          >
            {query ? "No database matches that filter." : "No organization has a database yet."}
          </p>
        ) : (
          <div className='flex flex-col'>
            {live.map((r) => (
              <OltpFleetRow
                key={r.org_id}
                row={r}
                selected={false}
                onSelect={() => onSelectOrg(r.org_id, "pointer")}
              />
            ))}
          </div>
        )}
      </div>

      {empty.length > 0 && (
        <div className='flex flex-col gap-2' data-testid='admin-oltp-unprovisioned'>
          <AdminSectionLabel trailing={String(empty.length)}>No database</AdminSectionLabel>
          <div className='grid gap-x-6 md:grid-cols-2'>
            {empty.map((r) => (
              <OltpUnprovisionedRow key={r.org_id} row={r} />
            ))}
          </div>
        </div>
      )}
    </div>
  );
};
