import {
  AlertDialog,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogDestructiveAction,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle
} from "@/components/ui/shadcn/alert-dialog";
import type { TaskRow } from "@/services/api/internalJobs";
import { shortId, taskKind } from "./tasksModel";

/** What a Stop is about: one task, named, or a count of selected ones. */
export type StopTarget = { kind: "one"; row: TaskRow } | { kind: "many"; ids: string[] };

const subject = (target: StopTarget): string =>
  target.kind === "one"
    ? `task ${shortId(target.row.task_id)} (${taskKind(target.row)}, ${
        target.row.workspace_name ?? target.row.workspace_id ?? "no workspace"
      })`
    : `${target.ids.length} selected task${target.ids.length === 1 ? "" : "s"}`;

/**
 * The confirm in front of Stop: it ends production work, so it names the task, its kind
 * and its workspace, and says what stopping does to a running and to an undriven one.
 */
export const StopTaskDialog = ({
  target,
  onClose,
  onConfirm,
  pending
}: {
  target: StopTarget | null;
  onClose: () => void;
  onConfirm: (target: StopTarget) => void;
  pending: boolean;
}) => (
  <AlertDialog open={target !== null} onOpenChange={(open) => !open && onClose()}>
    <AlertDialogContent data-testid='admin-internal-jobs-stop-dialog'>
      <AlertDialogHeader>
        <AlertDialogTitle>{target?.kind === "many" ? "Stop tasks" : "Stop task"}</AlertDialogTitle>
        <AlertDialogDescription>
          {target ? (
            <span className='font-medium text-foreground'>Stop {subject(target)}. </span>
          ) : null}
          Stops the run this task belongs to. A running task is asked to stop and winds down within
          a few seconds; one nobody is driving is ended at once.
        </AlertDialogDescription>
      </AlertDialogHeader>
      <AlertDialogFooter>
        <AlertDialogCancel data-testid='admin-internal-jobs-stop-cancel'>Cancel</AlertDialogCancel>
        <AlertDialogDestructiveAction
          disabled={pending}
          onClick={() => target && onConfirm(target)}
          data-testid='admin-internal-jobs-stop-confirm'
        >
          {target?.kind === "many" ? `Stop ${target.ids.length}` : "Stop"}
        </AlertDialogDestructiveAction>
      </AlertDialogFooter>
    </AlertDialogContent>
  </AlertDialog>
);
