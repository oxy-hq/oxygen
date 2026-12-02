import { Link } from "react-router-dom";
import { Button } from "@/components/ui/shadcn/button";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow
} from "@/components/ui/shadcn/table";
import { useCancelDecisionRun } from "@/hooks/api/useDecisions";
import type { DecisionRunListItem } from "@/types/decision";
import { isLive, MODE_LABELS, relativeTime, resultLine } from "../format";
import { useDecisionRoutes } from "../useDecisionRoutes";
import RunProgress from "./RunProgress";
import RunStatusBadge from "./RunStatusBadge";

/** One row per run, newest first, with Cancel on the ones still in flight. */
export default function RunsTable({ runs }: { runs: DecisionRunListItem[] }) {
  const routes = useDecisionRoutes();
  const cancel = useCancelDecisionRun();
  return (
    <Table>
      <TableHeader>
        <TableRow>
          <TableHead>Status</TableHead>
          <TableHead>Decision</TableHead>
          <TableHead>Mode</TableHead>
          <TableHead>Progress</TableHead>
          <TableHead>Result</TableHead>
          <TableHead>Queued</TableHead>
          <TableHead>
            <span className='sr-only'>Actions</span>
          </TableHead>
        </TableRow>
      </TableHeader>
      <TableBody>
        {runs.map((r) => (
          <TableRow key={r.run_id} data-testid={`decision-run-row-${r.run_id}`}>
            <TableCell className='align-top'>
              <RunStatusBadge status={r.status} />
            </TableCell>
            <TableCell className='align-top'>
              <Link
                to={routes.RUN(r.run_id)}
                className='font-medium font-mono text-sm hover:underline'
                data-testid={`decision-run-link-${r.run_id}`}
              >
                {r.decision}
              </Link>
              <div className='text-muted-foreground text-xs'>{r.app ?? "—"}</div>
            </TableCell>
            <TableCell className='align-top'>
              {MODE_LABELS[r.mode] ?? r.mode}
              <div className='text-muted-foreground text-xs'>{r.environment ?? "—"}</div>
            </TableCell>
            <TableCell className='align-top'>
              <RunProgress status={r.status} progress={r.progress} />
            </TableCell>
            <TableCell className='max-w-sm whitespace-normal align-top'>
              <span
                className={r.status === "failed" ? "text-destructive" : undefined}
                title={r.reach ?? undefined}
              >
                {resultLine(r)}
              </span>
            </TableCell>
            <TableCell className='whitespace-nowrap align-top text-muted-foreground'>
              <time dateTime={r.queued_at} title={new Date(r.queued_at).toLocaleString()}>
                {relativeTime(r.queued_at)}
              </time>
            </TableCell>
            <TableCell className='text-right align-top'>
              {isLive(r.status) && (
                <Button
                  size='sm'
                  variant='outline'
                  disabled={cancel.isPending && cancel.variables === r.run_id}
                  onClick={() => cancel.mutate(r.run_id)}
                  data-testid={`decision-run-cancel-${r.run_id}`}
                >
                  Cancel
                </Button>
              )}
            </TableCell>
          </TableRow>
        ))}
      </TableBody>
    </Table>
  );
}
