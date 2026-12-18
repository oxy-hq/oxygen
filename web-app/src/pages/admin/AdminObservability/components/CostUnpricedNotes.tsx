import type { OrgCost } from "@/services/api/adminObservability";
import { countOf } from "../../utils";
import { compact } from "../format";

type Totals = OrgCost["total"];

/** Sandbox and app calls: calls, not runs, so they get a figure of their own. */
export const PlatformCallsToken = ({ total }: { total: Totals }) =>
  total.platform_calls ? (
    <div className='space-y-0.5'>
      <dt className='text-muted-foreground'>Sandbox and app calls</dt>
      <dd className='font-medium tabular-nums'>{compact(total.platform_calls)}</dd>
    </div>
  ) : null;

/**
 * Named rather than folded into the total: the dollar figure excludes usage on
 * a model with no known price, and an operator comparing windows needs to know
 * when part of one could not be priced.
 */
export const UnpricedNotes = ({ total }: { total: Totals }) => (
  <>
    {total.unpriced_platform_calls ? (
      <p
        className='text-xs text-muted-foreground'
        data-testid='admin-observability-cost-unpriced-calls'
      >
        {countOf(total.unpriced_platform_calls, "sandbox or app call")} used a model with no known
        price — tokens counted, dollars excluded.
      </p>
    ) : null}
    {total.unpriced_runs > 0 ? (
      <p className='text-xs text-muted-foreground' data-testid='admin-observability-cost-unpriced'>
        {countOf(total.unpriced_runs, "run")} used a model with no known price — tokens counted,
        dollars excluded.
      </p>
    ) : null}
  </>
);
