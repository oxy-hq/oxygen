import { BuildingsIcon } from "@phosphor-icons/react";
import type { UseQueryResult } from "@tanstack/react-query";
import { AdminAsync } from "@/pages/admin/components/AdminAsync";
import { AdminEmptyState } from "@/pages/admin/components/AdminEmptyState";
import { countOf, formatCount } from "@/pages/admin/utils";
import type { Fleet } from "@/services/api/adminObservability";
import { FleetOverview } from "../../FleetOverview";

/**
 * The pane with no org selected: the fleet overview, unchanged — the sentence, the map of
 * cost against work, and the ranked list. "Who costs most" is a ranking, and a ranking
 * stays a table; the Organizations tier beside it is for moving, not for comparing.
 */
export const ObsFleetPane = ({ fleet, query }: { fleet: UseQueryResult<Fleet>; query: string }) => (
  <AdminAsync
    query={fleet}
    noun='the observability fleet'
    rows={6}
    isEmpty={(d) => d.rows.length === 0}
    empty={
      <AdminEmptyState
        icon={BuildingsIcon}
        title='No organizations to report on.'
        description='Orgs appear here as soon as they exist — with no spend and no traffic until they have some.'
        data-testid='admin-observability-empty'
      />
    }
  >
    {(data) => (
      <>
        {/* The server sends at most 500 orgs — the costliest — and the totals above them
            are over every org; a ranked table that does not say it was cut reads as the
            whole fleet. */}
        {data.truncated && data.total_orgs !== undefined && (
          <p
            className='mb-3 text-muted-foreground text-xs tabular-nums'
            data-testid='admin-observability-truncated'
          >
            Showing the {formatCount(data.rows.length)} costliest of{" "}
            {countOf(data.total_orgs, "organization")}.
          </p>
        )}
        <FleetOverview fleet={data} query={query} />
      </>
    )}
  </AdminAsync>
);
