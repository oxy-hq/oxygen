import { StatGrid, StatTile } from "@/pages/ide/Experiments/components/glance/StatTile";
import type { DecisionRunList } from "@/types/decision";
import { changedParameters, describeChanges } from "../format";

/**
 * The header tiles. Each is read from the list response; a figure the server
 * does not answer is left out rather than guessed.
 */
export default function SummaryTiles({ list }: { list: DecisionRunList }) {
  const latest = list.runs.find((r) => r.suggestion && r.status === "done");
  const failed = list.counts.failed ?? 0;
  return (
    <StatGrid className='sm:grid-cols-4' testId='decision-summary'>
      <StatTile
        id='in-flight'
        testId='decision-stat-in-flight'
        label='In flight'
        value={list.in_flight.count}
        sub={`of ${list.in_flight.max} allowed in this workspace`}
        tone={list.in_flight.count >= list.in_flight.max ? "warning" : undefined}
        hint='Queued and running runs. Starting one more past the limit is refused until one finishes or is cancelled.'
      />
      <StatTile
        id='compiled'
        testId='decision-stat-compiled'
        label='Decisions compiled'
        value={list.decisions === null ? "—" : list.decisions.length}
        sub={
          list.decisions === null
            ? "Nothing promoted yet: no decision can run"
            : "at the promoted revision"
        }
      />
      <StatTile
        id='failed'
        testId='decision-stat-failed'
        label='Failed'
        value={failed}
        sub='runs you can see'
        tone={failed > 0 ? "danger" : undefined}
      />
      <StatTile
        id='latest'
        testId='decision-stat-latest'
        label='Latest suggestion'
        value={
          latest?.suggestion
            ? describeChanges(
                changedParameters(latest.suggestion.baseline, latest.suggestion.parameters)
              )
            : "—"
        }
        sub={latest?.decision ?? "No finished optimize run on this page"}
      />
    </StatGrid>
  );
}
