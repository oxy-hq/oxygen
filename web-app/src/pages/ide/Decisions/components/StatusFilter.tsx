import { Button } from "@/components/ui/shadcn/button";
import { DECISION_RUN_STATUSES, type DecisionRunStatus } from "@/types/decision";
import { STATUS_LABELS } from "../format";

/** Status chips with their counts; `undefined` is every status. */
export default function StatusFilter({
  value,
  counts,
  onChange
}: {
  value: DecisionRunStatus | undefined;
  counts: Partial<Record<DecisionRunStatus, number>>;
  onChange: (status: DecisionRunStatus | undefined) => void;
}) {
  const total = Object.values(counts).reduce((a, b) => a + (b ?? 0), 0);
  return (
    <fieldset className='flex flex-wrap gap-1.5' aria-label='Filter by status'>
      <Button
        size='sm'
        variant={value === undefined ? "default" : "outline"}
        aria-pressed={value === undefined}
        onClick={() => onChange(undefined)}
        data-testid='decision-filter-all'
      >
        All <span className='tabular-nums opacity-70'>{total}</span>
      </Button>
      {DECISION_RUN_STATUSES.map((s) => (
        <Button
          key={s}
          size='sm'
          variant={value === s ? "default" : "outline"}
          aria-pressed={value === s}
          onClick={() => onChange(s)}
          data-testid={`decision-filter-${s}`}
        >
          {STATUS_LABELS[s]} <span className='tabular-nums opacity-70'>{counts[s] ?? 0}</span>
        </Button>
      ))}
    </fieldset>
  );
}
