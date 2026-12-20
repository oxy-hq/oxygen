import type { MonitorActivity } from "@/services/api/airhouseMonitor";
import type { ActivityView } from "../../activityModel";
import { FinishedTable } from "./FinishedTable";
import { RunningTable } from "./RunningTable";
import { TopTable } from "./TopTable";

/** The list the view control selected. */
export const ActivityList = ({ view, data }: { view: ActivityView; data: MonitorActivity }) => {
  switch (view) {
    case "running":
      return <RunningTable rows={data.running} showTenant cancellable />;
    case "slow":
      return (
        <FinishedTable
          id='slow'
          rows={data.slow}
          showTenant
          emptyTitle='No slow statements in the last hour.'
        />
      );
    case "failed":
      return (
        <FinishedTable
          id='failed'
          rows={data.failed}
          showTenant
          emptyTitle='No statement has failed lately.'
        />
      );
    case "top":
      return <TopTable rows={data.top} showTenant />;
  }
};
