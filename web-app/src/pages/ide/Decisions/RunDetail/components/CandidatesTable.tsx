import { Link } from "react-router-dom";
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
import {
  formatInterval,
  formatNumber,
  formatSigned,
  formatValue,
  isSignificant
} from "../../format";
import { useDecisionRoutes } from "../../useDecisionRoutes";
import { comparedMetrics, diffFor, holdoutBreaks, parameterNames, roleLabel } from "../candidates";

/** Every stored candidate: its parameters, its goal score and Δ vs live per metric. */
export default function CandidatesTable({
  runId,
  candidates
}: {
  runId: string;
  candidates: DecisionCandidate[];
}) {
  const routes = useDecisionRoutes();
  const params = parameterNames(candidates);
  const metrics = comparedMetrics(candidates);
  return (
    <section aria-label='Candidates' className='rounded-md border'>
      <div className='flex flex-wrap items-baseline justify-between gap-2 border-b px-3 py-2.5'>
        <h2 className='font-semibold text-sm'>Candidates</h2>
        <p className='text-muted-foreground text-xs'>
          Best first. Δ vs live is paired; the interval is 95%. Open a candidate for its detail.
        </p>
      </div>
      <div className='overflow-x-auto'>
        <Table className='tabular-nums'>
          <TableHeader>
            <TableRow>
              <TableHead>#</TableHead>
              <TableHead>Role</TableHead>
              {params.map((p) => (
                <TableHead key={p} className='font-mono'>
                  {p}
                </TableHead>
              ))}
              <TableHead className='text-right'>Score</TableHead>
              <TableHead className='text-right'>Scenarios</TableHead>
              {metrics.map((m) => (
                <TableHead key={m} className='text-right'>
                  Δ <span className='font-mono'>{m}</span>
                </TableHead>
              ))}
            </TableRow>
          </TableHeader>
          <TableBody>
            {candidates.map((c, i) => (
              <TableRow
                key={c.ordinal ?? `unranked-${i}`}
                className={cn(c.role === "baseline" && "bg-muted/40")}
                data-testid='decision-candidate-row'
              >
                <TableCell className='text-muted-foreground'>
                  {c.ordinal === null ? (
                    "—"
                  ) : (
                    <Link
                      to={routes.CANDIDATE(runId, c.ordinal)}
                      className='text-primary underline-offset-2 hover:underline'
                      data-testid='decision-candidate-link'
                    >
                      {c.ordinal}
                    </Link>
                  )}
                </TableCell>
                <TableCell>{roleLabel(c.role)}</TableCell>
                {params.map((p) => (
                  <TableCell key={p} className='font-medium'>
                    {formatValue(c.parameters[p])}
                  </TableCell>
                ))}
                <TableCell className='text-right'>
                  {c.score ? formatNumber(c.score.value) : "—"}
                  {c.score && !c.score.feasible && <BreaksNote violations={c.score.violations} />}
                  <BreaksNote violations={holdoutBreaks(c.score)} where=' on the holdout' />
                </TableCell>
                <TableCell className='text-right'>{c.scenarios_scored ?? "—"}</TableCell>
                {metrics.map((m) => {
                  const d = diffFor(c, m);
                  return (
                    <TableCell key={m} className='whitespace-nowrap text-right'>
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
                  );
                })}
              </TableRow>
            ))}
          </TableBody>
        </Table>
      </div>
    </section>
  );
}

/** "breaks N constraint(s)", the constraints' names on hover; nothing for none. */
function BreaksNote({
  violations,
  where = ""
}: {
  violations: { constraint: string }[];
  where?: string;
}) {
  if (violations.length === 0) return null;
  return (
    <div
      className='text-destructive text-xs'
      title={violations.map((v) => v.constraint).join(", ")}
      data-testid={where ? "decision-candidate-holdout-breaks" : undefined}
    >
      breaks {violations.length} constraint{violations.length === 1 ? "" : "s"}
      {where}
    </div>
  );
}
