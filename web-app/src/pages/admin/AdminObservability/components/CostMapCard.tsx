import { cn } from "@/libs/shadcn/utils";
import { AdminInfo } from "@/pages/admin/components/AdminInfo";
import { ADMIN_TONE } from "../../components/adminTone";
import { type FleetSummary, isCostJump, matchesQuery } from "../fleetSummary";
import { pct } from "../format";
import { RELIABILITY_DANGER_AT, reliabilityTone } from "../reliabilityTone";
import { CompositionKey } from "./CompositionBar";
import { CostUsageMap } from "./CostUsageMap";

/**
 * What the map's two marks of colour mean — named once, and only when the
 * fleet has an org that wears one, since colour here always means a problem.
 */
const StatusKey = ({ summary }: { summary: FleetSummary }) => {
  const jumps = summary.ranked.filter(isCostJump).length;
  const failing = summary.ranked.filter(
    (o) => reliabilityTone(o.row.failure_rate) === "danger"
  ).length;
  if (jumps === 0 && failing === 0) return null;
  return (
    <ul
      className='flex flex-wrap items-center gap-x-3 gap-y-1 text-muted-foreground text-xs'
      data-testid='admin-observability-status-key'
    >
      {jumps > 0 ? (
        <li className='flex items-center gap-1.5'>
          <span
            aria-hidden
            className={cn("inline-block size-2 rounded-full", ADMIN_TONE.warn.dot)}
          />
          Cost more than doubled ({jumps})
        </li>
      ) : null}
      {failing > 0 ? (
        <li className='flex items-center gap-1.5'>
          <span
            aria-hidden
            className='inline-block size-2.5 rounded-full border border-destructive'
          />
          App errors at {pct(RELIABILITY_DANGER_AT)} or more ({failing})
        </li>
      ) : null}
    </ul>
  );
};

/** The map of cost against work, with the key to its two marks of colour. */
export const CostMapCard = ({
  summary,
  computePriced,
  query,
  activeId,
  onActive,
  hrefFor
}: {
  summary: FleetSummary;
  computePriced: boolean;
  query: string;
  activeId: string | null;
  onActive: (id: string | null) => void;
  hrefFor: (orgId: string) => string;
}) => (
  <section className=' border border-border/60 bg-card'>
    <header className='flex flex-wrap items-baseline justify-between gap-x-4 gap-y-1 border-border/60 border-b px-4 py-2.5'>
      <h3 className='flex items-center gap-1.5 font-semibold text-md'>
        Cost against work
        <AdminInfo>
          Both axes are log scale. Diagonals are cost per run; higher and further left costs more
          for what it does.
        </AdminInfo>
      </h3>
    </header>
    <div className='px-2 pt-3 pb-1'>
      <CostUsageMap
        ranked={summary.ranked}
        activeId={activeId}
        onActive={onActive}
        matches={(o) => matchesQuery(o.row, query)}
        hrefFor={hrefFor}
      />
    </div>
    <div className='flex flex-wrap items-center justify-between gap-x-4 gap-y-1 border-border/60 border-t px-4 py-2'>
      <CompositionKey computePriced={computePriced} />
      <StatusKey summary={summary} />
    </div>
  </section>
);
