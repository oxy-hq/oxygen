import { useDecisionDetail } from "@/hooks/api/useDecisions";
import type { DecisionRunView } from "@/types/decision";
import { detailAbsence } from "../../RunDetail/components/DetailPanel";
import StepChart from "./StepChart";

/** How the candidate's entities moved step by step, when the run kept that detail. */
export default function StepsCard({
  run,
  ordinal
}: {
  run: DecisionRunView["run"];
  ordinal: number;
}) {
  const absent = detailAbsence(run.detail_status);
  const mine = useDecisionDetail(run.run_id, ordinal, absent === null);
  const live = useDecisionDetail(run.run_id, 0, absent === null && ordinal !== 0);
  const liveRows = ordinal === 0 ? mine.data?.rows : live.data?.rows;
  const error = mine.error ?? live.error;
  const kept = mine.data;
  const body = () => {
    if (absent !== null) return <p className='text-muted-foreground text-sm'>{absent}</p>;
    if (error) return <p className='text-destructive text-sm'>{error.message}</p>;
    if (!kept || !liveRows) return <p className='text-muted-foreground text-sm'>Loading…</p>;
    if (kept.rows.length === 0)
      return (
        <p className='text-muted-foreground text-sm'>
          {kept.reach ??
            "Not kept for this candidate. A run keeps step detail for live and its top candidates only."}
        </p>
      );
    return (
      <>
        {kept.reach && <p className='text-muted-foreground text-xs'>{kept.reach}</p>}
        <StepChart rows={kept.rows} live={liveRows} />
        <p className='mt-1 text-muted-foreground text-xs'>
          The band is p05 – p95 over the scenarios; the dashed line is live's p50.
          {kept.truncated ? " More rows were kept than one read returns." : ""}
        </p>
      </>
    );
  };
  return (
    <section aria-label='Step by step' className='rounded-md border p-3'>
      <h2 className='mb-2 font-semibold text-sm'>Step by step</h2>
      {body()}
    </section>
  );
}
