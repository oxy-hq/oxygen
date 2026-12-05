import { formatCount } from "../../utils";
import type { FleetSummary } from "../fleetSummary";
import { money, priorAmount } from "../format";

const Em = ({ children }: { children: React.ReactNode }) => (
  <span className='font-semibold text-foreground tabular-nums'>{children}</span>
);

/** Which way the total moved against the window before it, if that is known. */
const VersusClause = ({ versus, days }: { versus: FleetSummary["versus"]; days: number }) => {
  if (versus == null) return <>. </>;
  if (versus.kind === "new") {
    return (
      <>
        , against {priorAmount(versus.prior)} the {days} days before.{" "}
      </>
    );
  }
  if (versus.kind === "from") {
    return (
      <>
        , <Em>up from {money(versus.prior)}</Em> the {days} days before.{" "}
      </>
    );
  }
  return (
    <>
      ,{" "}
      <Em>
        {versus.change >= 0 ? "up" : "down"} {Math.abs(Math.round(versus.change * 100))}%
      </Em>{" "}
      on the {days} days before.{" "}
    </>
  );
};

/** How few orgs carry half and 80% of the total; said only for a fleet of three or more. */
const ConcentrationClause = ({ summary }: { summary: FleetSummary }) => {
  const { activeCount: n, toHalf, toEighty } = summary;
  if (n < 3 || toHalf == null || toEighty == null) return null;
  return (
    <>
      <Em>
        {toHalf} org{toHalf === 1 ? "" : "s"}
      </Em>{" "}
      carr{toHalf === 1 ? "ies" : "y"} half of it; <Em>{toEighty}</Em> carr
      {toEighty === 1 ? "ies" : "y"} 80%.{" "}
    </>
  );
};

const IdleClause = ({ idleCount }: { idleCount: number }) => {
  if (idleCount <= 0) return null;
  return (
    <>
      {idleCount} idle org{idleCount === 1 ? " is" : "s are"} set aside.
    </>
  );
};

/**
 * The page's first answer, in one sentence: the total, which way it moved,
 * and how concentrated it is. Concentration is the fact a ranked list implies
 * but never says — "three orgs carry half" is the margin conversation.
 */
export const FleetSentence = ({ summary, days }: { summary: FleetSummary; days: number }) => (
  <p className='max-w-4xl text-muted-foreground text-xs' data-testid='admin-observability-sentence'>
    <Em>{money(summary.total)}</Em> to serve{" "}
    <Em>
      {formatCount(summary.activeCount)} active org{summary.activeCount === 1 ? "" : "s"}
    </Em>{" "}
    over the last {days} days
    <VersusClause versus={summary.versus} days={days} />
    <ConcentrationClause summary={summary} />
    <IdleClause idleCount={summary.idleCount} />
  </p>
);
