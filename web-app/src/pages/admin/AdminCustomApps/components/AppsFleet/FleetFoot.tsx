import { AppWindowIcon } from "@phosphor-icons/react";
import { timeAgo } from "@/libs/utils/date";
import { AdminEmptyState } from "@/pages/admin/components/AdminEmptyState";
import type { FleetHealthResponse, FleetStorageResponse } from "@/types/apps";
import type { HiddenColumn } from "../../fleetColumns";
import type { FleetCounts } from "../AppBrowser/DetailPane";
import { type FleetPaging, FleetPartial } from "./FleetPartial";
import { FleetSummary } from "./FleetSummary";

/**
 * What sits under the fleet's rows: the empty state, the load-more line, the columns
 * that are not shown and why, how old the health column is, and the deployment summary.
 */
export function FleetFoot({
  empty,
  filtered,
  loaded,
  paging,
  hidden,
  fleet,
  summary
}: {
  /** The empty list's title, or `null` when there are rows. */
  empty: string | null;
  filtered: boolean;
  loaded: number;
  paging: FleetPaging | undefined;
  hidden: readonly HiddenColumn[];
  fleet: FleetHealthResponse | undefined;
  /** Deployment-wide facts; `null` under one org, where they would answer the wrong scope. */
  summary: { counts: FleetCounts; storage: FleetStorageResponse | undefined } | null;
}) {
  return (
    <>
      {empty !== null ? (
        <AdminEmptyState
          className='m-6'
          icon={AppWindowIcon}
          title={empty}
          description={
            filtered
              ? "Clear the filter to see the whole fleet."
              : "An app appears here once it is registered; builds arrive with oxyc publish."
          }
        />
      ) : null}

      {paging && <FleetPartial loaded={loaded} {...paging} />}

      {/* A column that vanished says why, once. Silence would leave an operator unable
        to tell "this deployment cannot measure that" from "someone removed it". */}
      {hidden.length > 0 && (
        <p
          className='border-t px-4 py-1.5 text-xs text-muted-foreground'
          data-testid='admin-apps-fleet-hidden-columns'
        >
          Not shown:{" "}
          {hidden.map((h, i) => (
            <span key={h.label}>
              {i > 0 && ", "}
              <span className='text-foreground/70'>{h.label}</span> — {h.why}
            </span>
          ))}
        </p>
      )}

      {/* How old the health column is, beside it. The endpoint returns
        `evaluated_at` so the page can say its own age (`useFleetHealth`), and
        nothing did: "nothing changed" and "nothing re-checked" looked the same. */}
      {fleet && (
        <p
          className='border-t px-4 py-1.5 text-xs text-muted-foreground'
          data-testid='admin-apps-fleet-evaluated'
          title={new Date(fleet.evaluated_at).toLocaleString()}
        >
          Health {timeAgo(fleet.evaluated_at)} · every minute
        </p>
      )}

      {/* Deployment-wide facts, so only on the deployment-wide view (`summary` is null under one org). */}
      {summary && <FleetSummary counts={summary.counts} storage={summary.storage} />}
    </>
  );
}

/**
 * What an empty list says, which is three different facts and not one with modifiers: a
 * filter that matched nothing, an org with no apps, and a deployment with none. The last
 * two must not borrow each other's sentence — "no custom apps on this deployment" under
 * one org would be a claim about the whole fleet from a view that cannot see it.
 */
export function emptyTitle(filtered: boolean, scopeOrg: string | null): string {
  if (filtered) return "Nothing matches.";
  if (scopeOrg) return `No custom apps under ${scopeOrg}.`;
  return "No custom apps on this deployment yet.";
}
