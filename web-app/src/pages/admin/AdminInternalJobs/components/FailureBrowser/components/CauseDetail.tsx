import { Link } from "react-router-dom";
import { Skeleton } from "@/components/ui/shadcn/skeleton";
import { cn } from "@/libs/shadcn/utils";
import ROUTES from "@/libs/utils/routes";
import { AdminAsync, type AdminAsyncQuery } from "@/pages/admin/components/AdminAsync";
import { AdminToneTag } from "@/pages/admin/components/AdminToneTag";
import { ADMIN_TONE } from "@/pages/admin/components/adminTone";
import { RailFallbackList } from "@/pages/admin/components/RailFallbackList";
import { relativeTime } from "@/pages/admin/utils";
import type { FailureGroup, QueueRow } from "@/services/api/internalJobs";
import { type FailureCause, jobsForCause } from "../../../failureCauses";
import { spanPhrase } from "../../../failureGroups";

/**
 * One cause, in the pane: the error once, in full — the most important text on the page,
 * so it wraps and is never cut — then how often and for how long, then every workspace it
 * reached. That last list is the `groupByCause` rule: state the failure once, list what it
 * took down beneath it.
 *
 * The jobs come from a second fetch (the recent failures), so how many of them this page
 * holds is said only once that fetch has answered: "0 of the latest 200" from a server
 * that did not answer would claim the cause's jobs aged out.
 */
export const CauseDetail = ({
  cause,
  recent,
  recentLimit,
  jobHref
}: {
  cause: FailureCause;
  recent: AdminAsyncQuery<QueueRow[]>;
  recentLimit: number;
  jobHref: (taskId: string) => string;
}) => {
  const shown = recent.data ? jobsForCause(recent.data, cause).length : null;
  const span = spanPhrase({
    ...cause.groups[0],
    occurrences: cause.occurrences,
    first_seen: cause.firstSeen,
    last_seen: cause.lastSeen
  });
  return (
    <div className='flex min-w-0 flex-col gap-4' data-testid='admin-internal-jobs-cause-detail'>
      <pre
        className='whitespace-pre-wrap break-words border border-destructive/30 bg-destructive/5 p-2.5 font-mono text-2xs text-destructive leading-relaxed'
        data-testid='admin-internal-jobs-cause-error'
      >
        {cause.error ?? cause.signature ?? "No error recorded on the run."}
      </pre>
      <p
        className='text-muted-foreground text-xs tabular-nums'
        data-testid='admin-internal-jobs-cause-sentence'
      >
        <span className='font-mono text-foreground'>{cause.taskType}</span> ·{" "}
        {cause.occurrences.toLocaleString("en-US")} failures {span}, last{" "}
        {relativeTime(cause.lastSeen)}
        {cause.dead > 0 ? ` · ${cause.dead} dead` : ""}
        {shown === null ? null : ` · ${shown} of the latest ${recentLimit} failed jobs`}
      </p>
      <section className='space-y-1.5'>
        <h3 className='font-semibold text-md'>Where it landed</h3>
        <ul
          className='grid grid-cols-[minmax(0,1fr)_auto_auto_auto] gap-x-4 border-t text-xs'
          data-testid='admin-internal-jobs-cause-workspaces'
        >
          {/* Keyed by the group's latest job: two platform groups with no workspace can
              share every other id the server sends. */}
          {cause.groups.map((g) => (
            <LandedRow key={g.latest_task_id} g={g} />
          ))}
        </ul>
      </section>
      {/* Below `lg` the Jobs column is hidden, and this is the only way to a job. */}
      <CauseJobsFallback cause={cause} recent={recent} jobHref={jobHref} />
    </div>
  );
};

/** The narrow-width jobs list, behind the same gate as the Jobs column. */
const CauseJobsFallback = ({
  cause,
  recent,
  jobHref
}: {
  cause: FailureCause;
  recent: AdminAsyncQuery<QueueRow[]>;
  jobHref: (taskId: string) => string;
}) => (
  <div className='lg:hidden'>
    <AdminAsync query={recent} noun='recent jobs' skeleton={<Skeleton className='h-24' />}>
      {(rows) => (
        <RailFallbackList
          title='Jobs'
          testId='admin-internal-jobs-jobs-fallback'
          empty='None among the latest failures.'
          items={jobsForCause(rows, cause).map((j) => ({
            id: j.task_id,
            href: jobHref(j.task_id),
            label: j.workspace_name ?? "No workspace",
            trailing: <JobTrailing job={j} />
          }))}
        />
      )}
    </AdminAsync>
  </div>
);

const JobTrailing = ({ job }: { job: QueueRow }) => (
  <>
    <span className='shrink-0 text-3xs text-muted-foreground tabular-nums'>
      {relativeTime(job.updated_at)}
    </span>
    {job.queue_status === "dead" ? (
      <AdminToneTag problem={{ label: "dead", tone: "danger" }} />
    ) : null}
  </>
);

const LandedRow = ({ g }: { g: FailureGroup }) => (
  <li className='col-span-full grid grid-cols-subgrid items-baseline border-b py-1.5'>
    <span className='min-w-0 truncate'>
      {g.workspace_id ? (
        <Link
          to={ROUTES.ADMIN.WORKSPACE_DETAIL(g.workspace_id)}
          className='font-medium underline-offset-2 hover:underline'
        >
          {g.workspace_name ?? g.workspace_id}
        </Link>
      ) : (
        <span className='font-medium'>No workspace</span>
      )}
      {g.org_id ? (
        <Link
          to={ROUTES.ADMIN.ORG_DETAIL(g.org_id)}
          className='ml-1.5 text-muted-foreground underline-offset-2 hover:underline'
        >
          {g.org_name ?? g.org_id}
        </Link>
      ) : null}
    </span>
    <span className='text-right tabular-nums'>
      {g.occurrences.toLocaleString("en-US")}×
      {g.dead > 0 ? (
        <span className={cn("ml-1", ADMIN_TONE.danger.text)}>{g.dead} dead</span>
      ) : null}
    </span>
    <span className='text-right text-muted-foreground tabular-nums'>
      {relativeTime(g.last_seen)}
    </span>
    {g.task_type === "compile" && g.workspace_id ? (
      <Link
        to={`${ROUTES.ADMIN.COMPILES}?ws=${encodeURIComponent(g.workspace_id)}`}
        className='font-medium underline-offset-2 hover:underline'
      >
        Compile history
      </Link>
    ) : (
      <span />
    )}
  </li>
);
