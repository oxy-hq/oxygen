import { InfoIcon, ProhibitIcon } from "@phosphor-icons/react";
import { useState } from "react";
import { Skeleton } from "@/components/ui/shadcn/skeleton";
import { isReplayGone, useAppReplay } from "@/hooks/api/customApps/useAppReplays";
import { timeAgo } from "@/libs/utils/date";
import { AdminAsync } from "@/pages/admin/components/AdminAsync";
import { AdminEmptyState } from "@/pages/admin/components/AdminEmptyState";
import type { Heatmap } from "@/services/api/appHeatmaps";
import type { CustomApp } from "@/types/apps";
import { RecordingLink } from "../RecordingLink";
import { HeatmapStage, type HeatPlacement } from "./HeatmapStage";

/**
 * The click map of one screen: the page drawn from the recording the server picked
 * (`sample`, a recent click on this screen), with the clicks over it.
 */
export const HeatmapPage = ({
  app,
  environment,
  heatmap
}: {
  app: CustomApp;
  environment: string;
  heatmap: Heatmap;
}) => {
  const sample = heatmap.sample;
  const recording = useAppReplay(app.org_slug, app.slug, sample?.recordingId ?? "", environment);
  const [placed, setPlaced] = useState<{ placement: HeatPlacement; outside: number }>({
    placement: "pending",
    outside: 0
  });
  const { placement, outside } = placed;

  if (!sample) {
    return (
      <AdminEmptyState
        size='inline'
        icon={ProhibitIcon}
        title='No recording of this screen to draw it from.'
        data-testid='admin-app-heatmap-no-sample'
      />
    );
  }
  if (isReplayGone(recording.error)) {
    return (
      <AdminEmptyState
        size='inline'
        icon={ProhibitIcon}
        title='The recording this screen is drawn from is gone.'
        description='Its clicks are still counted beside it.'
        data-testid='admin-app-heatmap-sample-gone'
      />
    );
  }
  return (
    <AdminAsync
      query={recording}
      noun='the page to draw the clicks on'
      skeleton={<Skeleton className='h-96 w-full' />}
    >
      {(data) => (
        <div className='flex flex-col gap-2'>
          <HeatmapStage
            events={data.events}
            atMs={sample.atMs}
            heatmap={heatmap}
            onPlaced={setPlaced}
          />
          <p
            className='flex flex-wrap items-center gap-x-1.5 text-muted-foreground text-xs'
            data-testid='admin-app-heatmap-drawn-from'
          >
            <span>Drawn on the page as it was {timeAgo(new Date(sample.atMs).toISOString())},</span>
            <RecordingLink app={app} recordingId={sample.recordingId}>
              in this recording
            </RecordingLink>
            {outside > 0 ? (
              <span>
                · {outside.toLocaleString()} {outside === 1 ? "click was" : "clicks were"} further
                down than {placement === "region" ? "this scrolling region" : "this page"} reaches.
              </span>
            ) : null}
          </p>
          {placement === "missing" ? (
            <p
              className='flex items-start gap-1.5 bg-muted/40 px-3 py-2 text-xs'
              data-testid='admin-app-heatmap-region-missing'
            >
              <InfoIcon className='mt-0.5 size-3 shrink-0 text-muted-foreground' aria-hidden />
              Drawn on the whole page: the scrolling region was not found in this recording.
            </p>
          ) : null}
        </div>
      )}
    </AdminAsync>
  );
};
