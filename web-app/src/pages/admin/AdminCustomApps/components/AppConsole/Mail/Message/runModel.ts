import type { MailRun } from "@/types/appMail";

const STATUS: Record<MailRun["status"], string> = {
  queued: "Waiting to run",
  running: "Running",
  done: "Done",
  failed: "Failed",
  cancelled: "Cancelled",
  timed_out: "Timed out"
};

const goesOn = ({ status }: MailRun) => status === "queued" || status === "running";

/** How a run went or goes, as one line, and the label its error needs, if any. */
export const describeRun = (run: MailRun) => {
  const retried = goesOn(run) && run.attempt > 1;
  const status =
    retried && run.status === "queued"
      ? "Failed, waiting to try again"
      : (STATUS[run.status] ?? run.status);
  return {
    status,
    tries: run.attempts > 1 ? `try ${run.attempt} of ${run.attempts}` : null,
    bad: run.status === "failed" || run.status === "timed_out",
    // While it goes on, the error is the one of the try before.
    errorLabel: retried && run.error ? "The try before said:" : null
  };
};
