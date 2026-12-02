import type { DecisionCandidate } from "@/types/decision";
import {
  changedParameters,
  formatInterval,
  formatSigned,
  formatValue,
  isSignificant
} from "../../format";

/**
 * An optimize's best candidate against the live parameters. The run never
 * writes a live value: whoever owns the parameters applies the change.
 */
export default function SuggestionCard({
  baseline,
  best,
  action
}: {
  baseline: DecisionCandidate;
  best: DecisionCandidate;
  /** What can be done with the suggestion, e.g. testing it live. */
  action?: React.ReactNode;
}) {
  const changes = changedParameters(baseline.parameters, best.parameters);
  return (
    <section
      aria-label='Suggested change'
      className='rounded-md border border-info/40 bg-info/5 p-4'
      data-testid='decision-suggestion'
    >
      <div className='font-semibold text-info text-xs uppercase tracking-wide'>
        Suggested change
      </div>
      {changes.length === 0 ? (
        <p className='mt-2 text-sm'>Keep the live parameters: no candidate beat them.</p>
      ) : (
        <div className='mt-2 flex flex-wrap gap-6'>
          {changes.map((c) => (
            <div key={c.name}>
              <div className='font-mono text-muted-foreground text-xs'>{c.name}</div>
              <div className='text-lg tabular-nums'>
                <span className='text-muted-foreground line-through'>{formatValue(c.from)}</span>{" "}
                <strong>→ {formatValue(c.to)}</strong>
              </div>
            </div>
          ))}
        </div>
      )}
      {(best.vs_baseline?.length ?? 0) > 0 && (
        <ul className='mt-3 flex flex-wrap gap-x-6 gap-y-1 text-sm'>
          {best.vs_baseline?.map((d) => (
            <li key={d.metric}>
              <span className='font-mono text-muted-foreground'>{d.metric}</span>{" "}
              <strong className='tabular-nums'>{formatSigned(d.mean_diff)}</strong>{" "}
              <span className='text-muted-foreground text-xs tabular-nums'>
                {formatInterval(d)}
              </span>
              {!isSignificant(d) && (
                <span className='ml-1 text-muted-foreground text-xs'>not significant</span>
              )}
            </li>
          ))}
        </ul>
      )}
      {changes.length > 0 && action && <div className='mt-3'>{action}</div>}
      <p className='mt-3 text-muted-foreground text-xs'>
        Paired against live on scenarios the search never saw. The run never changes a live value.
      </p>
    </section>
  );
}
