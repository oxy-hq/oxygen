import { CoinsIcon } from "@phosphor-icons/react";
import { useMemo, useState } from "react";
import { cn } from "@/libs/shadcn/utils";
import ROUTES from "@/libs/utils/routes";
import type { Fleet } from "@/services/api/adminObservability";
import { AdminEmptyState } from "../../components/AdminEmptyState";
import { ADMIN_TONE } from "../../components/adminTone";
import { formatCount } from "../../utils";
import { priorNote, summarizeFleet } from "../fleetSummary";
import { CostMapCard } from "./CostMapCard";
import { FleetRankedCard } from "./FleetRankedCard";
import { FleetSentence } from "./FleetSentence";
import { useFleetRankedList } from "./useFleetRankedList";

/**
 * The fleet, ranked by cost to serve: one sentence that states the total, a
 * map of cost against work, and the ranked list beside it.
 *
 * Built for ~100 orgs. The map holds every active org at any count; the list
 * shows the top of the ranking and folds the long tail into one line; idle
 * orgs are counted, not drawn — the question this page answers first is who
 * costs most, and forty rows of $0 would bury it.
 */
export const FleetOverview = ({ fleet, query }: { fleet: Fleet; query: string }) => {
  const summary = useMemo(() => summarizeFleet(fleet), [fleet]);
  const [activeId, setActiveId] = useState<string | null>(null);
  const list = useFleetRankedList(summary, query);

  // Carry the window: a 7- or 90-day list must not land on the 30-day console
  // and refetch everything for the default.
  const hrefFor = (orgId: string) =>
    `${ROUTES.ADMIN.OBSERVABILITY_ORG(orgId)}?days=${fleet.window_days}`;

  return (
    <div className='space-y-3' data-testid='admin-observability-fleet'>
      <FleetSentence summary={summary} days={fleet.window_days} />

      {summary.ranked.length === 0 ? (
        <AdminEmptyState
          icon={CoinsIcon}
          title='Nothing cost anything in this window.'
          description={`${summary.idleCount} organization${summary.idleCount === 1 ? " is" : "s are"} idle: no LLM spend, no runs and no app traffic.`}
          data-testid='admin-observability-fleet-empty'
        />
      ) : (
        <div className='grid items-start gap-4 lg:grid-cols-[minmax(0,1.6fr)_minmax(22rem,1fr)]'>
          <CostMapCard
            summary={summary}
            computePriced={fleet.compute_priced}
            query={query}
            activeId={activeId}
            onActive={setActiveId}
            hrefFor={hrefFor}
          />
          <FleetRankedCard
            total={summary.total}
            query={query}
            list={list}
            activeId={activeId}
            onActive={setActiveId}
            hrefFor={hrefFor}
          />
        </div>
      )}

      <FleetNotes fleet={fleet} unpriced={summary.unpriced} />
    </div>
  );
};

/**
 * What the totals do not include, said once under the page rather than as a
 * dash in every row.
 */
const FleetNotes = ({ fleet, unpriced }: { fleet: Fleet; unpriced: number }) => {
  const notes: { key: string; text: string; warn?: boolean }[] = [];
  if (!fleet.storage_read) {
    notes.push({
      key: "storage",
      warn: true,
      text: "Couldn’t read storage for this window, so every total leaves storage out — not because nothing was stored."
    });
  }
  if (!fleet.apps_measured) {
    notes.push({
      key: "apps",
      text: "Custom-app traffic is not measured on this deployment, so totals carry no egress or compute."
    });
  }
  if (!fleet.prior_read) {
    notes.push({ key: "prior", text: priorNote(fleet) });
  }
  if (unpriced > 0) {
    notes.push({
      key: "unpriced",
      text: `${formatCount(unpriced)} run${unpriced === 1 ? "" : "s"} used a model with no known price — counted as runs, not in dollars.`
    });
  }
  if (notes.length === 0) return null;
  return (
    <ul className='space-y-0.5 text-xs' data-testid='admin-observability-fleet-notes'>
      {notes.map((n) => (
        <li
          key={n.key}
          data-testid={`admin-observability-note-${n.key}`}
          className={cn(n.warn ? ADMIN_TONE.warn.text : "text-muted-foreground")}
        >
          {n.text}
        </li>
      ))}
    </ul>
  );
};
