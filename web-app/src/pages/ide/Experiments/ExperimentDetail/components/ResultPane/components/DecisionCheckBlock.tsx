import { Link } from "react-router-dom";
import { useDecisionRoutes } from "@/pages/ide/Decisions/useDecisionRoutes";
import { reportFormat } from "@/pages/ide/Experiments/format";
import type { DecisionVerdict, ReportView } from "@/types/experiment";
import Section from "../../Section";
import HowCalculated from "./HowCalculated";

export const DECISION_VERDICT_LABEL: Record<DecisionVerdict, string> = {
  agrees: "Agrees with the decision",
  contradicts: "Contradicts the decision",
  cannot_tell: "Can't tell"
};

/**
 * A decision's suggestion, tested live: what the decision run predicted the
 * candidate would gain, frozen at registration, against what was measured. The
 * sentence is the server's `statement`, verbatim.
 */
export default function DecisionCheckBlock({ report }: { report: ReportView }) {
  const routes = useDecisionRoutes();
  const d = report.decision_check;
  if (!d) {
    if (!report.decision_check_note) return null;
    return (
      <Section title='The decision it tested' testId='experiment-report-decision'>
        <p className='whitespace-pre-wrap text-sm' data-testid='experiment-report-decision-note'>
          {report.decision_check_note}
        </p>
      </Section>
    );
  }
  const fmt = reportFormat(report);
  const predictedRange =
    d.predicted_interval.low !== null && d.predicted_interval.high !== null
      ? `, simulated ${fmt.interval(d.predicted_interval.low, d.predicted_interval.high)}`
      : "";
  return (
    <Section title='The decision it tested' testId='experiment-report-decision'>
      <dl className='grid grid-cols-[max-content_1fr] gap-x-6 gap-y-1 text-sm'>
        <dt className='text-muted-foreground'>Decision</dt>
        <dd>
          <span className='font-mono'>{d.decision}</span>, candidate {d.candidate} of run{" "}
          <Link className='font-mono underline' to={routes.RUN(d.run_id)}>
            {d.run_id.slice(0, 8)}
          </Link>
        </dd>
        <dt className='text-muted-foreground'>Predicted</dt>
        <dd data-testid='experiment-report-decision-predicted'>
          {fmt.signed(d.predicted)}
          {predictedRange} <span className='text-muted-foreground'>(from {d.metric})</span>
        </dd>
        <dt className='text-muted-foreground'>Measured</dt>
        <dd>
          {fmt.signed(d.measured)}, interval{" "}
          {fmt.interval(d.measured_interval.low, d.measured_interval.high)}
        </dd>
      </dl>
      <p
        className='mt-2 mb-2 whitespace-pre-wrap font-medium text-sm'
        data-testid='experiment-report-decision-statement'
        data-verdict={d.verdict}
      >
        {DECISION_VERDICT_LABEL[d.verdict]}: {d.statement}
      </p>
      <HowCalculated>
        <p>
          The prediction was frozen with the design at registration, so it could not be adjusted
          after the effect was seen. A prediction inside the measured interval is not contradicted;
          it is not proven to the dollar either.
        </p>
      </HowCalculated>
    </Section>
  );
}
