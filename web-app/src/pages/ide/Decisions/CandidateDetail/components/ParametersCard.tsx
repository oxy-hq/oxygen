import { cn } from "@/libs/shadcn/utils";
import type { DecisionCandidate } from "@/types/decision";
import { formatNumber, formatValue } from "../../format";

/** The candidate's parameters beside live's, the moved ones marked; then its score. */
export default function ParametersCard({
  candidate,
  live
}: {
  candidate: DecisionCandidate;
  live: DecisionCandidate | null;
}) {
  const names = Object.keys(candidate.parameters);
  const score = candidate.score;
  return (
    <section aria-label='Parameters' className='rounded-md border p-3'>
      <h2 className='font-semibold text-sm'>Parameters</h2>
      <dl className='mt-2 grid w-fit grid-cols-3 gap-x-4 gap-y-1 text-sm tabular-nums'>
        <dt className='text-muted-foreground text-xs'>Parameter</dt>
        <dd className='text-muted-foreground text-xs'>This candidate</dd>
        <dd className='text-muted-foreground text-xs'>Live</dd>
        {names.map((n) => {
          const moved = live !== null && live.parameters[n] !== candidate.parameters[n];
          return (
            <div key={n} className='contents' data-testid='decision-candidate-param'>
              <dt className='font-mono'>{n}</dt>
              <dd className={cn(moved && "font-semibold text-primary")}>
                {formatValue(candidate.parameters[n])}
              </dd>
              <dd className='text-muted-foreground'>
                {live ? formatValue(live.parameters[n]) : "—"}
              </dd>
            </div>
          );
        })}
      </dl>
      <div className='mt-3 border-t pt-2 text-sm'>
        <span className='text-muted-foreground'>Goal score </span>
        <span className='font-semibold tabular-nums'>
          {score ? formatNumber(score.value) : "—"}
        </span>
        {candidate.scenarios_scored !== null && (
          <span className='text-muted-foreground'> on {candidate.scenarios_scored} scenarios</span>
        )}
        {score && !score.feasible && (
          <ul className='mt-1 text-destructive text-xs'>
            {score.violations.map((v) => (
              <li key={v.constraint}>
                Breaks <span className='font-mono'>{v.constraint}</span>: {formatNumber(v.lhs)}{" "}
                against {formatNumber(v.rhs)} (off by {formatNumber(Math.abs(v.margin))})
              </li>
            ))}
          </ul>
        )}
      </div>
    </section>
  );
}
