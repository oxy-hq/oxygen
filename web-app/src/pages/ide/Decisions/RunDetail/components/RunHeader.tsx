import { ArrowLeftIcon } from "@phosphor-icons/react";
import { Link } from "react-router-dom";
import { Button } from "@/components/ui/shadcn/button";
import { useCancelDecisionRun } from "@/hooks/api/useDecisions";
import type { DecisionRunView } from "@/types/decision";
import RunStatusBadge from "../../components/RunStatusBadge";
import { isLive, MODE_LABELS } from "../../format";
import { useDecisionRoutes } from "../../useDecisionRoutes";

export default function RunHeader({ run }: { run: DecisionRunView["run"] }) {
  const routes = useDecisionRoutes();
  const cancel = useCancelDecisionRun();
  const meta = [
    MODE_LABELS[run.mode] ?? run.mode,
    run.environment,
    run.app,
    `queued ${new Date(run.queued_at).toLocaleString()}`
  ].filter(Boolean);
  return (
    <div className='flex flex-wrap items-start justify-between gap-3 border-border border-b px-4 py-2.5'>
      <div className='min-w-0'>
        <Link
          to={routes.ROOT}
          className='inline-flex items-center gap-1 text-muted-foreground text-xs hover:text-foreground'
        >
          <ArrowLeftIcon aria-hidden className='size-3' /> Decisions
        </Link>
        <div className='mt-1 flex flex-wrap items-center gap-2'>
          <h1
            className='truncate font-mono font-semibold text-base'
            data-testid='decision-run-title'
          >
            {run.decision}
          </h1>
          <RunStatusBadge status={run.status} />
        </div>
        <p className='text-muted-foreground text-xs'>{meta.join(" · ")}</p>
      </div>
      {isLive(run.status) && (
        <Button
          variant='outline'
          size='sm'
          disabled={cancel.isPending}
          onClick={() => cancel.mutate(run.run_id)}
          data-testid='decision-run-cancel'
        >
          Cancel run
        </Button>
      )}
    </div>
  );
}
