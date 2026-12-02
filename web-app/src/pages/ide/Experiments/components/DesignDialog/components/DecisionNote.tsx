import { Button } from "@/components/ui/shadcn/button";
import { formatNumber, formatSigned } from "@/pages/ide/Decisions/format";
import type { SectionProps } from "./fields";

/**
 * The decision suggestion this experiment tests. Its numbers came from the run,
 * so the form shows them and can drop the link, never edit it.
 */
export default function DecisionNote({ form }: Pick<SectionProps, "form">) {
  const d = form.watch("decision");
  if (!d) return null;
  const range =
    d.predicted_low !== undefined && d.predicted_high !== undefined
      ? ` (simulated ${formatNumber(d.predicted_low)} to ${formatNumber(d.predicted_high)})`
      : "";
  return (
    <div
      className='flex flex-wrap items-start justify-between gap-2 rounded-md border border-info/40 bg-info/5 p-3 text-sm'
      data-testid='experiment-design-decision'
    >
      <p className='min-w-0 flex-1'>
        Tests decision <span className='font-mono'>{d.name}</span>, candidate {d.candidate} of run{" "}
        <span className='font-mono'>{d.run_id.slice(0, 8)}</span>. Predicted{" "}
        <strong>{formatSigned(d.predicted)}</strong> per unit-period{range}, from {d.metric}. It is
        frozen with the design and compared with the measured effect in the report.
        {d.parameters && Object.keys(d.parameters).length > 0 && (
          <span className='mt-1 block' data-testid='experiment-design-decision-parameters'>
            The lever is handed{" "}
            {Object.entries(d.parameters)
              .map(([name, c]) => `${name} ${String(c.from)} → ${String(c.to)}`)
              .join(", ")}{" "}
            as <span className='font-mono'>{"{{ parameters }}"}</span>: the candidate's values when
            it turns on, the live ones when it turns off.
          </span>
        )}
      </p>
      <Button
        type='button'
        size='sm'
        variant='ghost'
        onClick={() => form.setValue("decision", null, { shouldDirty: true })}
      >
        Unlink
      </Button>
    </div>
  );
}
