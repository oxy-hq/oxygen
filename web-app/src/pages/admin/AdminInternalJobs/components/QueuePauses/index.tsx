import { useState } from "react";
import { Button } from "@/components/ui/shadcn/button";
import { useDeletePause, usePauses } from "@/hooks/api/internalJobs";
import { AdminAsync } from "@/pages/admin/components/AdminAsync";
import { AdminInfo } from "@/pages/admin/components/AdminInfo";
import type { QueuePause } from "@/services/api/internalJobs";
import { useLive } from "../../LiveContext";
import { PauseDialog } from "./PauseDialog";
import { PauseRow } from "./PauseRow";
import { isPausesHidden } from "./pausesModel";
import { ResumeDialog } from "./ResumeDialog";

/**
 * Queue pauses: hold new runs of everything, one kind or one workspace from starting,
 * and lift the hold. Directly under the health ribbon, because a pause explains an
 * empty-looking queue. Platform-wide staff only: a bounded grant gets 404 from the list,
 * and then the whole control is absent rather than broken.
 */
export const QueuePauses = () => {
  const { paused } = useLive();
  const pauses = usePauses({ paused });
  if (pauses.isError && isPausesHidden(pauses.error)) return null;
  return (
    <section className='space-y-2' data-testid='admin-internal-jobs-pauses'>
      <AdminAsync query={pauses} noun='queue pauses' rows={1}>
        {(data) => (
          <PausesBody
            pauses={data.pauses}
            appHolds={data.app_holds ?? []}
            functionPauses={data.function_pauses ?? []}
          />
        )}
      </AdminAsync>
    </section>
  );
};

const PausesBody = ({
  pauses,
  appHolds,
  functionPauses
}: {
  pauses: QueuePause[];
  appHolds: QueuePause[];
  functionPauses: QueuePause[];
}) => {
  const [pausing, setPausing] = useState(false);
  const [resuming, setResuming] = useState<QueuePause | null>(null);
  const resume = useDeletePause();

  return (
    <>
      <header className='flex items-center justify-between gap-3'>
        <h3 className='flex items-center gap-1.5 font-semibold text-md'>
          Queue pauses
          <AdminInfo>
            A pause holds queue-claimed work at selection: schedules, pipelines, functions, compiles
            and queued chats. Nothing is lost; held work starts when the pause lifts. It shows in
            the audit log.
          </AdminInfo>
        </h3>
        <Button
          size='sm'
          variant='outline'
          onClick={() => setPausing(true)}
          data-testid='admin-internal-jobs-pause-open'
        >
          Pause…
        </Button>
      </header>

      {pauses.length === 0 ? (
        <p className='text-muted-foreground text-xs' data-testid='admin-internal-jobs-pauses-none'>
          Nothing is paused.
        </p>
      ) : (
        <div className='space-y-1.5' data-testid='admin-internal-jobs-pauses-list'>
          {pauses.map((p) => (
            <PauseRow key={p.id} pause={p} onResume={() => setResuming(p)} />
          ))}
        </div>
      )}

      {appHolds.length > 0 && (
        <div className='space-y-1.5' data-testid='admin-internal-jobs-app-holds'>
          <h4 className='flex items-center gap-1.5 font-medium text-xs'>
            App holds
            <AdminInfo>
              An app holding its own queued work (ctx.tasks.hold): tasks, cron fires, Run now and
              event deliveries of one app environment wait, queued and untouched. The app or its
              admins set and lift it; resuming here lifts it too.
            </AdminInfo>
          </h4>
          {appHolds.map((p) => (
            <PauseRow key={p.id} pause={p} tone='muted' onResume={() => setResuming(p)} />
          ))}
        </div>
      )}

      {functionPauses.length > 0 && (
        <div className='space-y-1.5' data-testid='admin-internal-jobs-function-pauses'>
          <h4 className='flex items-center gap-1.5 font-medium text-xs'>
            Function pauses
            <AdminInfo>
              An operator's pause of one app function, set in the app's console (functions access):
              its queued runs in every environment of the app wait, queued and untouched, and a call
              to it is refused. Resume it in the app's console.
            </AdminInfo>
          </h4>
          {functionPauses.map((p) => (
            <PauseRow key={p.id} pause={p} onResume={() => setResuming(p)} />
          ))}
        </div>
      )}

      <PauseDialog open={pausing} onOpenChange={setPausing} />
      <ResumeDialog
        pause={resuming}
        pending={resume.isPending}
        onClose={() => setResuming(null)}
        onConfirm={(p) => resume.mutate(p.id, { onSettled: () => setResuming(null) })}
      />
    </>
  );
};
