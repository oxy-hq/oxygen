import { StatGrid, StatTile } from "@/pages/ide/Experiments/components/glance/StatTile";
import type { DecisionRunView } from "@/types/decision";
import { duration, formatNumber, progressLabel } from "../../format";

/** What the run is and what it ran under, read straight off the run row. */
export default function RunFacts({ view }: { view: DecisionRunView }) {
  const { run, candidates } = view;
  const infeasible = candidates.filter((c) => c.role === "infeasible").length;
  const wall = duration(
    run.started_at,
    run.finished_at ?? (run.started_at ? new Date().toISOString() : null)
  );
  return (
    <StatGrid className='sm:grid-cols-5' testId='decision-run-facts'>
      <StatTile id='progress' label='Progress' value={progressLabel(run.status, run.progress)} />
      <StatTile
        id='candidates'
        label='Candidates'
        value={candidates.length}
        sub={infeasible > 0 ? `${infeasible} infeasible` : "the baseline included"}
      />
      <StatTile
        id='wall'
        label='Wall time'
        value={wall ?? "—"}
        sub={
          run.budgets.wall_seconds
            ? `budget ${formatNumber(run.budgets.wall_seconds)} s`
            : undefined
        }
      />
      <StatTile
        id='cells'
        label='Cell budget'
        value={run.budgets.max_cells ? formatNumber(run.budgets.max_cells) : "Server cap"}
        sub='entities × scenarios × steps × candidates'
      />
      <StatTile
        id='seed'
        label='Seed'
        value={<span className='font-mono text-sm'>{run.seed ?? "—"}</span>}
        sub={
          run.hashes.spec ? `spec ${run.hashes.spec.slice(0, 12)}` : "pinned when the run starts"
        }
      />
    </StatGrid>
  );
}
