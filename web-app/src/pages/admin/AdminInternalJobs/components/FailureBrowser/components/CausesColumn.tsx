import { WarningIcon } from "@phosphor-icons/react";
import { AdminToneTag } from "@/pages/admin/components/AdminToneTag";
import { ColumnPane } from "../../../../AdminCustomApps/components/AppBrowser/ColumnPane";
import type { SelectHow } from "../../../../AdminCustomApps/components/AppBrowser/useColumnKeys";
import {
  type CausesSummary,
  causeLabel,
  causesInOrder,
  causeTone,
  type FailureCause
} from "../../../failureCauses";
import type { FailureSelection } from "../../../useFailureSelection";

/** The row that stands for every cause. */
export const ALL_CAUSES = "__all__";

/**
 * The first tier: every cause in the window, under its task type, most failures first.
 * A row is the first line of the error and its count, toned by `causeTone` — danger for
 * a cause still firing or with a dead job, warn for one gone quiet. How many workspaces it
 * reached is on hover and in the pane.
 */
export const CausesColumn = ({
  causes,
  summary,
  selection,
  onLeaveColumn
}: {
  causes: readonly FailureCause[];
  summary: CausesSummary;
  selection: FailureSelection;
  onLeaveColumn: (delta: -1 | 1) => void;
}) => (
  <ColumnPane
    id='causes'
    label='Causes'
    depth={0}
    width='w-80 2xl:w-96'
    testIdPrefix='admin-internal-jobs-browser'
    selectedId={selection.cause ?? ALL_CAUSES}
    empty='Nothing has failed in the window.'
    onSelect={(id, how: SelectHow) => selection.selectCause(id === ALL_CAUSES ? null : id, how)}
    onLeaveColumn={onLeaveColumn}
    rows={[
      {
        id: ALL_CAUSES,
        label: "All causes",
        href: selection.hrefFor({ cause: null, job: null }),
        children: (
          <>
            <WarningIcon className='size-3.5 shrink-0' aria-hidden />
            <span className='min-w-0 flex-1 truncate'>All causes</span>
            <span className='shrink-0 tabular-nums opacity-60'>{summary.causes}</span>
          </>
        )
      },
      ...causesInOrder(causes).map((cause) => ({
        id: cause.id,
        label: causeLabel(cause),
        href: selection.hrefFor({ cause: cause.id, job: null }),
        group: cause.taskType,
        children: <CauseCell cause={cause} />
      }))
    ]}
  />
);

const CauseCell = ({ cause }: { cause: FailureCause }) => {
  const reach = cause.groups.length;
  return (
    <>
      <span className='size-3.5 shrink-0' aria-hidden />
      <span className='min-w-0 flex-1 truncate font-mono text-2xs' title={causeLabel(cause)}>
        {causeLabel(cause)}
      </span>
      {reach > 1 ? (
        <span className='shrink-0 text-3xs tabular-nums opacity-60' title={`${reach} workspaces`}>
          {reach} ws
        </span>
      ) : null}
      <AdminToneTag
        problem={{ label: `${cause.occurrences.toLocaleString("en-US")}×`, tone: causeTone(cause) }}
        title={`${cause.occurrences} failures${cause.dead ? `, ${cause.dead} dead` : ""}`}
      />
    </>
  );
};
