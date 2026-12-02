import { Fragment } from "react";
import { Link } from "react-router-dom";
import { eyebrow } from "@/components/ui/reference/tokens";
import { cn } from "@/libs/shadcn/utils";
import { AdminToneTag } from "@/pages/admin/components/AdminToneTag";
import { relativeTime } from "@/pages/admin/utils";
import { causeLabel, causesInOrder, causeTone, type FailureCause } from "../../../failureCauses";
import type { FailureSelection } from "../../../useFailureSelection";

/**
 * Every cause in the window, given the whole browser's width: what an operator opens this
 * page to read. The Causes column it stands in for is a 320px tier of one truncated mono
 * line, where `usage backfill of workspace …: airhouse: refusing to…` could not be told
 * from the next row; here a row shows the error's first two lines (`line-clamp-2`), and a
 * click opens the cause with its full text.
 *
 * Grouped under the task type, worst first, as the column is (`causesInOrder`). One grid
 * on the list, rows as subgrids, so the counts line up down the page.
 */
export const CausesList = ({
  causes,
  selection
}: {
  causes: readonly FailureCause[];
  selection: FailureSelection;
}) => {
  const ordered = causesInOrder(causes);
  return (
    <ol
      className='grid grid-cols-[minmax(0,1fr)_auto_auto_auto] gap-x-4'
      aria-label='Causes'
      data-testid='admin-internal-jobs-causes-list'
    >
      {ordered.map((cause, i) => (
        <Fragment key={cause.id}>
          {cause.taskType !== ordered[i - 1]?.taskType ? (
            <li aria-hidden className={cn(eyebrow, "col-span-full border-b pt-3 pb-1 first:pt-0")}>
              {cause.taskType}
            </li>
          ) : null}
          <CauseRow cause={cause} href={selection.hrefFor({ cause: cause.id, job: null })} />
        </Fragment>
      ))}
    </ol>
  );
};

const CauseRow = ({ cause, href }: { cause: FailureCause; href: string }) => {
  const reach = cause.groups.length;
  return (
    <li className='col-span-full grid grid-cols-subgrid border-b'>
      <Link
        to={href}
        className='col-span-full grid grid-cols-subgrid items-baseline py-1.5 hover:bg-accent focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring'
        data-testid={`admin-internal-jobs-cause-row-${cause.id}`}
      >
        <span className='line-clamp-2 min-w-0 break-words px-1 font-mono text-2xs'>
          {causeLabel(cause)}
        </span>
        <span className='text-muted-foreground text-xs tabular-nums'>
          {reach === 1 ? "1 workspace" : `${reach} workspaces`}
        </span>
        <span className='text-right text-muted-foreground text-xs tabular-nums'>
          {relativeTime(cause.lastSeen)}
        </span>
        <span className='pr-1 text-right'>
          <AdminToneTag
            problem={{
              label: `${cause.occurrences.toLocaleString("en-US")}×`,
              tone: causeTone(cause)
            }}
            title={`${cause.occurrences} failures${cause.dead ? `, ${cause.dead} dead` : ""}`}
          />
        </span>
      </Link>
    </li>
  );
};
