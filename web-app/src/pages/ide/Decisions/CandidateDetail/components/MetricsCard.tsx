import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow
} from "@/components/ui/shadcn/table";
import { cn } from "@/libs/shadcn/utils";
import type { DecisionCandidate } from "@/types/decision";
import { formatInterval, formatNumber, formatSigned, isSignificant } from "../../format";
import { diffFor } from "../../RunDetail/candidates";

/** Every metric's spread over the scenarios, live's mean, and the paired Δ vs live. */
export default function MetricsCard({
  candidate,
  live
}: {
  candidate: DecisionCandidate;
  live: DecisionCandidate | null;
}) {
  const metrics = Object.entries(candidate.metrics ?? {});
  return (
    <section aria-label='Metrics' className='rounded-md border'>
      <div className='flex flex-wrap items-baseline justify-between gap-2 border-b px-3 py-2.5'>
        <h2 className='font-semibold text-sm'>Metrics</h2>
        <p className='text-muted-foreground text-xs'>
          Over the scenarios it was scored on. Δ vs live is paired; the interval is 95%.
        </p>
      </div>
      {metrics.length === 0 ? (
        <p className='p-3 text-muted-foreground text-sm'>No metrics were stored for it.</p>
      ) : (
        <Table className='tabular-nums'>
          <TableHeader>
            <TableRow>
              <TableHead>Metric</TableHead>
              <TableHead className='text-right'>Mean</TableHead>
              <TableHead className='text-right'>p50</TableHead>
              <TableHead className='text-right'>p05 – p95</TableHead>
              <TableHead className='text-right'>Live mean</TableHead>
              <TableHead className='text-right'>Δ vs live</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {metrics.map(([name, m]) => {
              const d = diffFor(candidate, name);
              return (
                <TableRow key={name} data-testid='decision-candidate-metric'>
                  <TableCell className='font-mono'>{name}</TableCell>
                  <TableCell className='text-right'>{formatNumber(m.mean)}</TableCell>
                  <TableCell className='text-right'>{formatNumber(m.quantiles.p50)}</TableCell>
                  <TableCell className='text-right text-muted-foreground'>
                    {formatNumber(m.quantiles.p05)} – {formatNumber(m.quantiles.p95)}
                  </TableCell>
                  <TableCell className='text-right text-muted-foreground'>
                    {formatNumber(live?.metrics?.[name]?.mean)}
                  </TableCell>
                  <TableCell className='whitespace-nowrap text-right'>
                    {d ? (
                      <>
                        <span className={cn(isSignificant(d) && "font-semibold")}>
                          {formatSigned(d.mean_diff)}
                        </span>{" "}
                        <span className='text-muted-foreground text-xs'>{formatInterval(d)}</span>
                      </>
                    ) : (
                      <span className='text-muted-foreground'>—</span>
                    )}
                  </TableCell>
                </TableRow>
              );
            })}
          </TableBody>
        </Table>
      )}
    </section>
  );
}
