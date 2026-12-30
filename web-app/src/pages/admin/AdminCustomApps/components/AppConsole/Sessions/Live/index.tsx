import { UsersIcon } from "@phosphor-icons/react";
import { useState } from "react";
import { Button } from "@/components/ui/shadcn/button";
import { useLiveViewers } from "@/hooks/api/customApps/useAppLiveReplays";
import { isReplayStoreMissing } from "@/hooks/api/customApps/useAppReplays";
import { cn } from "@/libs/shadcn/utils";
import { AdminAsync } from "@/pages/admin/components/AdminAsync";
import { AdminEmptyState } from "@/pages/admin/components/AdminEmptyState";
import { AdminKpiStrip } from "@/pages/admin/components/AdminKpiStrip";
import { ADMIN_TONE } from "@/pages/admin/components/adminTone";
import type { LiveViewer } from "@/services/api/appReplays";
import type { CustomApp } from "@/types/apps";
import { relativeTime } from "../../../AppDetail/components/Activity/relativeTime";
import { ConsolePanel } from "../../../ConsolePanel";
import type { Scope } from "../../pages/layout";
import { SessionDialog } from "../SessionDialog";
import { personLabel } from "../SessionList";
import { ReplayStoreMissing } from "../SessionsEmpty";
import { LivePlayer } from "./LivePlayer";
import {
  activeThenIdle,
  idleLabel,
  isIdle,
  LIVE_BEHIND_SECONDS,
  livePeople,
  peopleCount,
  screensNow
} from "./live";

/**
 * Who is in the app now, where they are, and a way to watch one of them. Re-read every
 * ten seconds while this tab is open and the browser tab is visible. A person whose page
 * is on screen but sent nothing for a minute is listed as idle, after the active ones, for
 * up to fifteen minutes; a hidden or closed page is left out.
 */
export const LiveTab = ({
  app,
  environment,
  scope
}: {
  app: CustomApp;
  environment: string;
  scope: Scope;
}) => {
  const viewers = useLiveViewers(app.org_slug, app.slug, environment);
  const [watching, setWatching] = useState<LiveViewer | null>(null);

  return (
    <div className='flex flex-col gap-3' data-testid='admin-app-live'>
      <ConsolePanel
        id='live'
        title='In the app now'
        scope={scope}
        info={`Everyone with the app on screen, re-read every 10 seconds: active when their browser sent part of their session in the last minute, idle (with how long) when it has sent nothing since, which it does while nothing on the page changes. An idle person is listed for up to 15 minutes; a tab in the background or closed is left out. What you see is about ${LIVE_BEHIND_SECONDS} seconds behind.`}
      >
        {isReplayStoreMissing(viewers.error) ? (
          <div className='-m-3'>
            <ReplayStoreMissing />
          </div>
        ) : (
          <AdminAsync
            query={viewers}
            noun='who is in the app'
            rows={2}
            isEmpty={(list) => list.length === 0}
            empty={
              <AdminEmptyState
                size='inline'
                icon={UsersIcon}
                title='Nobody is in the app right now.'
                description='Only an app that records sessions shows who is in it.'
                data-testid='admin-app-live-empty'
              />
            }
          >
            {(list) => (
              <LiveViewers
                viewers={list}
                watching={watching?.recordingId ?? null}
                onWatch={setWatching}
              />
            )}
          </AdminAsync>
        )}
      </ConsolePanel>
      <SessionDialog
        open={watching !== null}
        title='Watching live'
        description='One person using the app now, a few seconds behind.'
        onClose={() => setWatching(null)}
        testId='admin-app-live-dialog'
      >
        {watching ? (
          <LivePlayer
            key={watching.recordingId}
            app={app}
            environment={environment}
            scope={scope}
            viewer={watching}
            onClose={() => setWatching(null)}
          />
        ) : null}
      </SessionDialog>
    </div>
  );
};

export const LiveViewers = ({
  viewers,
  watching,
  onWatch
}: {
  viewers: LiveViewer[];
  watching: string | null;
  onWatch: (viewer: LiveViewer) => void;
}) => {
  const { active, idle } = activeThenIdle(viewers);
  const people = livePeople(viewers);
  const screens = screensNow(viewers);
  return (
    <div className='flex flex-col gap-3'>
      <AdminKpiStrip
        data-testid='admin-app-live-kpis'
        items={[
          {
            id: "people",
            label: "Active now",
            value: people.active.toLocaleString(),
            caption: peopleCount(people.active),
            quiet: people.active === 0
          },
          {
            id: "idle",
            label: "Idle",
            value: people.idle.toLocaleString(),
            caption: `${peopleCount(people.idle)}, quiet over a minute`,
            quiet: people.idle === 0
          },
          {
            id: "screens",
            label: "Screens",
            value: screens.length.toLocaleString(),
            caption: screens[0] ? `busiest: ${screens[0].path}` : undefined
          }
        ]}
      />
      <ul className='flex flex-wrap gap-1.5' data-testid='admin-app-live-screens'>
        {screens.map((s) => (
          <li key={s.path} className='flex items-center gap-1.5 bg-muted px-1.5 py-0.5 text-xs'>
            <span className='font-mono'>{s.path}</span>
            <span className='text-muted-foreground tabular-nums'>{s.people}</span>
          </li>
        ))}
      </ul>
      <div className='-mx-3 -mb-3 overflow-x-auto border-border/60 border-t'>
        <table className='w-full whitespace-nowrap text-xs' data-testid='admin-app-live-list'>
          <thead>
            <tr className='border-border/60 border-b text-left text-muted-foreground'>
              <th className='px-3 py-2 font-medium'>Person</th>
              <th className='px-3 py-2 font-medium'>Now</th>
              <th className='px-3 py-2 font-medium'>On</th>
              <th className='px-3 py-2 text-right font-medium'>Since</th>
              <th className='px-3 py-2 text-right font-medium'>Width</th>
              <th className='px-3 py-2' />
            </tr>
          </thead>
          <tbody>
            {[...active, ...idle].map((v) => (
              <tr
                key={v.recordingId}
                className='border-border/60 border-b last:border-b-0'
                data-testid={`admin-app-live-row-${v.recordingId}`}
              >
                <td className='px-3 py-1.5 font-mono'>{personLabel(v)}</td>
                <td className='px-3 py-1.5'>
                  <NowCell viewer={v} />
                </td>
                <td className='px-3 py-1.5 font-mono'>{v.currentPath || "/"}</td>
                <td
                  className='px-3 py-1.5 text-right text-muted-foreground'
                  title={new Date(v.startedAt).toLocaleString()}
                >
                  {relativeTime(v.startedAt)}
                </td>
                <td className='px-3 py-1.5 text-right tabular-nums'>{v.viewportWidth} px</td>
                <td className='px-3 py-1.5 text-right'>
                  <Button
                    variant={watching === v.recordingId ? "secondary" : "outline"}
                    size='sm'
                    className='h-6 px-2 text-xs'
                    onClick={() => onWatch(v)}
                    disabled={watching === v.recordingId}
                    data-testid={`admin-app-live-watch-${v.recordingId}`}
                  >
                    {watching === v.recordingId ? "Watching" : "Watch"}
                  </Button>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </div>
  );
};

/** Active with an ink dot; idle muted, with how long ("Idle 4 min"). */
const NowCell = ({ viewer }: { viewer: LiveViewer }) => {
  const idle = isIdle(viewer);
  return (
    <span
      className={cn("flex items-center gap-1.5", idle && "text-muted-foreground")}
      title={idle ? `Last sent ${new Date(viewer.lastSeenAt).toLocaleString()}` : undefined}
      data-testid={`admin-app-live-now-${viewer.recordingId}`}
    >
      <span
        className={cn("size-1.5 shrink-0", idle ? ADMIN_TONE.muted.dot : ADMIN_TONE.ok.dot)}
        aria-hidden
      />
      {idle ? idleLabel(viewer.idleSeconds ?? 0) : "Active"}
    </span>
  );
};
