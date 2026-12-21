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
import { nothingDrawnSentence, undrawnOf, undrawnSentence } from "./drawnClicks";
import { HeatmapStage, type HeatPlacement } from "./HeatmapStage";

/**
 * The click map of one screen: the page drawn from the recording the server picked
 * (`sample`, the recording in which the screen was tallest when clicked, at that click),
 * with the clicks of the busiest region over it and a count of the ones it leaves out.
 * A screen whose every click was on a fixed bar has no sample, and says so.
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

  if (!sample) return <NoSample heatmap={heatmap} />;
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
          <HeatmapCaption app={app} sample={sample} placement={placement} outside={outside} />
          <UndrawnLine heatmap={heatmap} />
        </div>
      )}
    </AdminAsync>
  );
};

/** No page to draw on: the screen's clicks were all where a page has no place for them,
 *  or there were none. */
const NoSample = ({ heatmap }: { heatmap: Heatmap }) => {
  const undrawn = undrawnOf(heatmap);
  if (undrawn && undrawn.total > 0) {
    return (
      <AdminEmptyState
        size='inline'
        icon={ProhibitIcon}
        title='Nothing on this screen to draw on a page.'
        description={nothingDrawnSentence(undrawn)}
        data-testid='admin-app-heatmap-nothing-drawn'
      />
    );
  }
  return (
    <AdminEmptyState
      size='inline'
      icon={ProhibitIcon}
      title='No recording of this screen to draw it from.'
      data-testid='admin-app-heatmap-no-sample'
    />
  );
};

/**
 * What the map under it is: the recording the page was drawn from, and the clicks the
 * layer could not place.
 */
const HeatmapCaption = ({
  app,
  sample,
  placement,
  outside
}: {
  app: CustomApp;
  sample: NonNullable<Heatmap["sample"]>;
  placement: HeatPlacement;
  outside: number;
}) => (
  <>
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
          · {outside.toLocaleString()} {outside === 1 ? "click was" : "clicks were"} further down
          than {placement === "region" ? "this scrolling region" : "this page"} reaches.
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
  </>
);

/**
 * The clicks on the screen the map does not show: those in other scrolling regions and
 * on fixed bars, so the map is never read as the whole screen when it is not.
 */
const UndrawnLine = ({ heatmap }: { heatmap: Heatmap }) => {
  const undrawn = undrawnOf(heatmap);
  if (!undrawn) return null;
  return (
    <p
      className='flex items-start gap-1.5 bg-muted/40 px-3 py-2 text-xs'
      title={undrawn.regions.map((r) => `${r.name}: ${r.clicks.toLocaleString()}`).join(" · ")}
      data-testid='admin-app-heatmap-undrawn'
    >
      <InfoIcon className='mt-0.5 size-3 shrink-0 text-muted-foreground' aria-hidden />
      {undrawnSentence(undrawn)}
    </p>
  );
};
