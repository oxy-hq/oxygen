import type { DecisionSensitivity } from "@/types/decision";
import { formatNumber } from "../../format";

/**
 * The goal as each lever moves, the others held at the best. Under a halving
 * search few neighbours of the best score every scenario, so a lever can have
 * a single point.
 */
export default function SensitivityPanel({ sensitivity }: { sensitivity: DecisionSensitivity }) {
  const params = sensitivity.parameters ?? [];
  const ys = params.flatMap((p) => p.points.map(([, y]) => y));
  const lo = Math.min(...ys);
  const hi = Math.max(...ys);
  const width = (y: number) =>
    hi > lo ? Math.max(4, Math.round((100 * (y - lo)) / (hi - lo))) : 100;
  return (
    <section aria-label='Sensitivity' className='flex flex-col gap-3 rounded-md border p-3'>
      <h2 className='font-semibold text-sm'>Sensitivity</h2>
      <p className='text-muted-foreground text-xs'>
        Goal score as each lever moves, the others held at the best. A wider spread means the lever
        matters more.
      </p>
      {params.length === 0 && <p className='text-muted-foreground text-sm'>No parameter points.</p>}
      {params.map((p) => (
        <div key={p.parameter} className='flex flex-col gap-1'>
          <div className='flex justify-between text-xs'>
            <span className='font-medium font-mono'>{p.parameter}</span>
            <span className='text-muted-foreground'>
              {p.spread === null ? "one point" : `spread ${formatNumber(p.spread)}`}
            </span>
          </div>
          {p.points.map(([x, y]) => (
            <div
              key={x}
              className='grid grid-cols-[3.5rem_minmax(0,1fr)_6rem] items-center gap-2 text-xs'
            >
              <span className='text-muted-foreground tabular-nums'>{formatNumber(x)}</span>
              <div className='h-2 rounded-full bg-muted'>
                <div className='h-2 rounded-full bg-primary' style={{ width: `${width(y)}%` }} />
              </div>
              <span className='text-right tabular-nums'>{formatNumber(y)}</span>
            </div>
          ))}
        </div>
      ))}
      {(sensitivity.edges_used?.length ?? 0) > 0 && (
        <div className='text-muted-foreground text-xs'>
          Edges used: {sensitivity.edges_used?.map((e) => `${e.edge} (${e.source})`).join(", ")}
        </div>
      )}
    </section>
  );
}
