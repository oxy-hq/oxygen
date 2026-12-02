import type { ReactNode } from "react";

export interface DetailFact {
  label: string;
  value: ReactNode;
}

/** A pane's label/value list: muted labels, values in the foreground, one per line. */
export const DetailFacts = ({ facts, testId }: { facts: DetailFact[]; testId: string }) => (
  <dl
    className='grid grid-cols-[auto_1fr] gap-x-6 gap-y-1.5 border-y py-3 text-xs'
    data-testid={testId}
  >
    {facts.map((f) => (
      <div key={f.label} className='col-span-full grid grid-cols-subgrid'>
        <dt className='text-muted-foreground'>{f.label}</dt>
        <dd className='min-w-0 tabular-nums'>{f.value}</dd>
      </div>
    ))}
  </dl>
);
