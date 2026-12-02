import { useEffect, useMemo, useState } from "react";
import { AdminSectionLabel } from "@/pages/admin/components/AdminSectionLabel";
import type { AirhouseFleet } from "@/services/api/airhouseAdmin";
import { isProvisioned, matchesQuery } from "../../../airhouseBrowserModel";
import { bySeverityThenName, countBySeverity, type Severity, severityOf } from "../../../severity";
import { AirhouseFleetTable } from "../../AirhouseFleetTable";
import { FleetFilterChips } from "../../FleetFilterChips";
import { UnprovisionedSection } from "../../UnprovisionedSection";

/**
 * Below this many, the "No warehouse" list opens by default: a collapse that
 * hides four rows costs a click and saves nothing.
 */
const UNPROVISIONED_INLINE_MAX = 8;

/**
 * `All warehouses`: the triage queue the page used to be, now the browser's overview.
 *
 * **The list is still here, and that is the point** — the custom-app browser's rule. The
 * columns answer "where is acme's warehouse?"; "which tenants are broken, and how do they
 * compare?" is a question across rows, and a table sorted by severity answers it better
 * than a column can. The summary counts *are* the filter, so "2 without a service
 * account" is one click from those two rows.
 */
export const AirhouseFleetOverview = ({
  fleet,
  query
}: {
  fleet: AirhouseFleet;
  query: string;
}) => {
  const [severity, setSeverity] = useState<Severity | null>(null);
  // `null` until the operator decides, so the default can depend on how big
  // the list turns out to be.
  const [unprovisionedOpen, setUnprovisionedOpen] = useState<boolean | null>(null);

  const { live, empty, counts, provisionedTotal, total, unprovisionedTotal } = useMemo(() => {
    const all = fleet.rows;
    const provisioned = all.filter(isProvisioned);
    return {
      // Counts come from the whole provisioned fleet, not the filtered view —
      // a chip that renumbered itself as you filtered would make the fleet look
      // like it changed when only the question did.
      counts: countBySeverity(provisioned),
      provisionedTotal: provisioned.length,
      total: all.length,
      live: provisioned
        .filter((r) => matchesQuery(r, query))
        .filter((r) => severity === null || severityOf(r) === severity)
        .sort(bySeverityThenName),
      empty: all.filter((r) => !isProvisioned(r) && matchesQuery(r, query)),
      // The unfiltered size — see `showUnprovisioned`.
      unprovisionedTotal: all.length - provisioned.length
    };
  }, [fleet, query, severity]);

  // Starting a search forgets an earlier explicit collapse. Without this, an
  // operator who opened the section to browse and then closed it pinned it shut
  // for the rest of the session — and every later search left the rows it
  // matched behind a disclosure, which is the "the search found nothing"
  // problem the rule below exists to prevent, back permanently and silently.
  const searching = query.trim() !== "";
  useEffect(() => {
    if (searching) setUnprovisionedOpen(null);
    // `[searching]` is a boolean, so this fires on the TRANSITION into a search
    // and not on every keystroke — which is what makes a collapse chosen
    // *during* one hold.
  }, [searching]);

  // Open when collapsing earns nothing: a short list, or one the operator has
  // already narrowed themselves. An explicit click still wins over both.
  //
  // The threshold reads the UNFILTERED count on purpose: swapping in
  // `empty.length` would pass every test here and re-introduce a collapsed
  // 200-row section springing open as a query passed eight and re-collapsing
  // when it cleared — the fleet appearing to change when only the question did.
  const showUnprovisioned =
    unprovisionedOpen ?? (searching || unprovisionedTotal <= UNPROVISIONED_INLINE_MAX);

  return (
    <div className='flex flex-col gap-3' data-testid='admin-airhouse-overview'>
      <FleetFilterChips
        counts={counts}
        total={provisionedTotal}
        active={severity}
        onChange={setSeverity}
      />

      {/* Which half was cut decides the words. The cap normally falls on workspaces
          without a warehouse, so every provisioned tenant is on the page — but when the
          provisioned half hits its own cap, a warehouse may be missing, and the first
          sentence would assert the opposite of what happened. The filter is
          client-side, so it cannot reach a truncated row; nothing here suggests it. */}
      {(fleet.truncated?.provisioned || fleet.truncated?.unprovisioned) && (
        <p className='text-warning text-xs' data-testid='admin-airhouse-truncated'>
          {fleet.truncated.provisioned
            ? "More rows exist than are shown, including workspaces that have a warehouse."
            : `Every provisioned workspace is shown; the ones without a warehouse are the first ${total - provisionedTotal} by name.`}
        </p>
      )}

      <div className='flex flex-col gap-2' data-testid='admin-airhouse-provisioned'>
        <AdminSectionLabel trailing={String(live.length)}>Provisioned</AdminSectionLabel>
        {live.length === 0 ? (
          <p
            className='px-1 py-2 text-muted-foreground text-xs'
            data-testid='admin-airhouse-provisioned-empty'
          >
            {severity || query
              ? "No warehouse matches that filter."
              : "No workspace has a warehouse yet."}
          </p>
        ) : (
          <AirhouseFleetTable rows={live} />
        )}
      </div>

      {/* Hidden entirely while a severity filter is on: severity is a property of a
          provisioned tenant, so a list of workspaces that have none is not an answer to
          "show me the broken ones". */}
      {severity === null && empty.length > 0 && (
        <UnprovisionedSection
          rows={empty}
          open={showUnprovisioned}
          onToggle={() => setUnprovisionedOpen(!showUnprovisioned)}
        />
      )}
    </div>
  );
};
