import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow
} from "@/components/ui/shadcn/table";
import { useDecisionDetail } from "@/hooks/api/useDecisions";
import type { DecisionRunView } from "@/types/decision";
import { formatNumber, hasDetail } from "../../format";

const SHOWN_ROWS = 200;

/** Why there is no detail to read, in words; `null` when there is. */
export function detailAbsence(status: string | null): string | null {
  if (hasDetail(status)) return null;
  if (!status)
    return "Not kept for this run. Start a run with detail on to keep per-entity, per-step quantiles for the baseline and the top candidates.";
  if (status.startsWith("unavailable"))
    return `Unavailable: ${status.slice("unavailable: ".length) || "no Airhouse"}`;
  if (status.startsWith("failed"))
    return `Writing detail failed: ${status.slice("failed: ".length)}`;
  return status;
}

/** The baseline's per-entity detail (the first rows), read from the workspace's Airhouse. */
export default function DetailPanel({ run }: { run: DecisionRunView["run"] }) {
  const absent = detailAbsence(run.detail_status);
  const { data, error, isPending } = useDecisionDetail(run.run_id, 0, absent === null);
  return (
    <section
      aria-label='Per-entity detail'
      className='rounded-md border p-3'
      data-testid='decision-detail'
    >
      <h2 className='font-semibold text-sm'>Per-entity detail</h2>
      {absent !== null ? (
        <p className='mt-1 text-muted-foreground text-sm'>{absent}</p>
      ) : error ? (
        <p className='mt-1 text-destructive text-sm'>{error.message}</p>
      ) : isPending ? (
        <p className='mt-1 text-muted-foreground text-sm'>Loading…</p>
      ) : (
        <>
          {data.reach && <p className='mt-1 text-muted-foreground text-xs'>{data.reach}</p>}
          <div className='mt-2 max-h-96 overflow-auto'>
            <Table className='tabular-nums'>
              <TableHeader>
                <TableRow>
                  <TableHead>Entity</TableHead>
                  <TableHead>Field</TableHead>
                  <TableHead className='text-right'>Step</TableHead>
                  <TableHead className='text-right'>p50</TableHead>
                  <TableHead className='text-right'>p05 – p95</TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                {data.rows.slice(0, SHOWN_ROWS).map((r) => (
                  <TableRow key={`${r.entity}-${r.field}-${r.t}`}>
                    <TableCell className='font-mono'>{r.entity}</TableCell>
                    <TableCell className='font-mono'>{r.field}</TableCell>
                    <TableCell className='text-right'>{r.t}</TableCell>
                    <TableCell className='text-right'>{formatNumber(r.quantiles.p50)}</TableCell>
                    <TableCell className='text-right text-muted-foreground'>
                      {formatNumber(r.quantiles.p05)} – {formatNumber(r.quantiles.p95)}
                    </TableCell>
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          </div>
          <p className='mt-1 text-muted-foreground text-xs'>
            Baseline rows
            {data.rows.length > SHOWN_ROWS ? `, first ${SHOWN_ROWS} of ${data.rows.length}` : ""}
            {data.truncated ? " (more were kept than one read returns)" : ""}.
          </p>
        </>
      )}
    </section>
  );
}
