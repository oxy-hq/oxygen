import { Link } from "react-router-dom";
import { useExperiments } from "@/hooks/api/useExperiments";
import StateBadge from "@/pages/ide/Experiments/components/StateBadge";
import { DECISION_VERDICT_LABEL } from "@/pages/ide/Experiments/ExperimentDetail/components/ResultPane/components/DecisionCheckBlock";
import { useExperimentRoutes } from "@/pages/ide/Experiments/useExperimentRoutes";
import { formatNumber, formatSigned } from "../../format";
import { liveTestsOf } from "../livePrediction";

/**
 * The decision's track record: every experiment that tests one of its
 * suggestions, what the decision predicted, and what the experiment measured.
 * A measurement shows only once the experiment has reported.
 */
export default function LiveTestsPanel({ decision }: { decision: string }) {
  const { data } = useExperiments();
  const routes = useExperimentRoutes();
  const tests = liveTestsOf(data ?? [], decision);
  return (
    <section
      aria-label='Live tests'
      className='rounded-md border p-4'
      data-testid='decision-live-tests'
    >
      <h2 className='font-semibold text-sm'>Live tests</h2>
      {tests.length === 0 ? (
        <p className='mt-2 text-muted-foreground text-sm'>
          No suggestion of this decision has been tested live yet.
        </p>
      ) : (
        <ul className='mt-2 flex flex-col divide-y text-sm'>
          {tests.map((e) => {
            const d = e.definition.outcome.decision;
            const check = e.report_glance?.decision_check;
            return (
              <li
                key={e.name}
                className='flex flex-wrap items-center gap-x-4 gap-y-1 py-2'
                data-testid='decision-live-test'
              >
                <Link to={routes.DETAIL(e.name)} className='font-mono hover:underline'>
                  {e.name}
                </Link>
                <StateBadge state={e.status} retrospective={e.retrospective} />
                <span className='text-muted-foreground'>
                  candidate {d?.candidate} · {d?.metric}
                </span>
                <span className='tabular-nums'>
                  predicted <strong>{formatSigned(d?.predicted)}</strong>
                </span>
                {check && (
                  <>
                    <span className='tabular-nums'>
                      measured <strong>{formatSigned(check.measured)}</strong>{" "}
                      <span className='text-muted-foreground text-xs'>
                        [{formatNumber(check.measured_interval.low)},{" "}
                        {formatNumber(check.measured_interval.high)}]
                      </span>
                    </span>
                    <span data-verdict={check.verdict}>
                      {DECISION_VERDICT_LABEL[check.verdict]}
                    </span>
                  </>
                )}
              </li>
            );
          })}
        </ul>
      )}
    </section>
  );
}
