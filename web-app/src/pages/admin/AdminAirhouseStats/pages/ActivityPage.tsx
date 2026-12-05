import { useSearchParams } from "react-router-dom";
import { useMonitorActivity } from "@/hooks/api/airhouse/useAirhouseMonitor";
import type { MonitorActivity } from "@/services/api/airhouseMonitor";
import { AdminAsync } from "../../components/AdminAsync";
import { AdminDetailTabs } from "../../components/AdminDetailTabs";
import {
  ACTIVITY_VIEWS,
  type ActivityView,
  parseView,
  VIEW_LABEL,
  viewNote
} from "../activityModel";
import { ActivityList } from "../components/activity/ActivityLists";
import { WriteLocks } from "../components/activity/WriteLocks";
import { MonitorLoading } from "../components/MonitorLoading";
import { SourceNotRead } from "../components/SourceNotRead";

const COUNT: Record<ActivityView, (data: MonitorActivity) => number> = {
  running: (d) => d.running.length,
  slow: (d) => d.slow.length,
  failed: (d) => d.failed.length,
  top: (d) => d.top.length
};

/** Who holds a write lock, what is running, and what has been slow or has failed. */
export const ActivityPage = () => {
  const activity = useMonitorActivity();
  const [params, setParams] = useSearchParams();
  const view = parseView(params.get("view"));
  return (
    <AdminAsync
      query={activity}
      noun='activity'
      skeleton={<MonitorLoading id='activity' what='activity' rows={6} />}
    >
      {(data) =>
        data.sources.pods.state !== "ok" ? (
          <SourceNotRead id='activity' what='Activity' source={data.sources.pods} />
        ) : (
          <>
            <WriteLocks locks={data.write_locks} />
            <div className='space-y-2' data-testid='admin-airhouse-monitor-activity-lists'>
              <AdminDetailTabs
                value={view}
                onChange={(next) => setParams({ view: next }, { replace: true })}
                tabs={ACTIVITY_VIEWS.map((id) => ({
                  id,
                  label: VIEW_LABEL[id],
                  count: COUNT[id](data)
                }))}
              />
              <p
                className='text-muted-foreground text-xs'
                data-testid='admin-airhouse-monitor-view-note'
              >
                {viewNote(view, data.slow_threshold_ms)}
                {data.truncated ? " The lists are cut at their limit." : ""}
              </p>
              <ActivityList view={view} data={data} />
            </div>
          </>
        )
      }
    </AdminAsync>
  );
};
