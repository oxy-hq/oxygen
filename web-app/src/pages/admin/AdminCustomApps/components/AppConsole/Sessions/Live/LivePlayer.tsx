import { SignOutIcon } from "@phosphor-icons/react";
import { useEffect, useState } from "react";
import { Button } from "@/components/ui/shadcn/button";
import { useLiveReplayFeed } from "@/hooks/api/customApps/useAppLiveReplays";
import { isReplayGone } from "@/hooks/api/customApps/useAppReplays";
import { cn } from "@/libs/shadcn/utils";
import { timeAgo } from "@/libs/utils/date";
import { ADMIN_TONE } from "@/pages/admin/components/adminTone";
import type { LiveViewer } from "@/services/api/appReplays";
import type { CustomApp } from "@/types/apps";
import { ConsolePanel } from "../../../ConsolePanel";
import type { Scope } from "../../pages/layout";
import { ReplayStage } from "../ReplayStage";
import { personLabel } from "../SessionList";
import { afterRead, LIVE_BEHIND_SECONDS, type LiveState } from "./live";
import { useLiveReplayer } from "./useLiveReplayer";

/**
 * Watching one person as they use the app: their recording read once, then the chunks
 * that arrive every few seconds, played as they come. Once nothing new has come for a
 * minute and a half it says they may have left and asks every thirty seconds instead,
 * and plays on if the same recording goes on.
 */
export const LivePlayer = ({
  app,
  environment,
  scope,
  viewer,
  onClose
}: {
  app: CustomApp;
  environment: string;
  scope: Scope;
  viewer: LiveViewer;
  onClose: () => void;
}) => {
  const [watch] = useState(() => Date.now());
  const [state, setState] = useState<LiveState>(() => ({ lastNewAt: Date.now(), leftAt: null }));
  const { leftAt } = state;
  const feed = useLiveReplayFeed(app.org_slug, app.slug, viewer.recordingId, environment, {
    watch,
    quiet: leftAt !== null
  });
  const live = useLiveReplayer();
  const { push } = live;
  // A poll reads the last three hours only, so a person quiet for longer answers 404:
  // they have left, which the status line already says. Anything else is a failure.
  const failed = feed.isError && !(leftAt !== null && isReplayGone(feed.error));

  useEffect(() => {
    const batch = feed.data;
    if (!batch) return;
    push(batch.events);
    setState((s) => afterRead(s, batch.events.length, Date.now()));
  }, [feed.data, push]);

  return (
    <ConsolePanel
      id='live-player'
      title={personLabel(viewer)}
      scope={scope}
      info={`Their session as it happens, about ${LIVE_BEHIND_SECONDS} seconds behind: the browser sends it in pieces every few seconds.`}
      actions={
        <Button
          variant='outline'
          size='sm'
          className='h-7 px-2 text-xs'
          onClick={onClose}
          data-testid='admin-app-live-stop'
        >
          Stop watching
        </Button>
      }
    >
      <div className='flex flex-col gap-3' data-testid='admin-app-live-player'>
        <p className='flex items-center gap-1.5 text-xs' data-testid='admin-app-live-status'>
          {leftAt !== null ? (
            <>
              <SignOutIcon className='size-3 text-muted-foreground' aria-hidden />
              Last activity {timeAgo(new Date(leftAt).toISOString())}: they may have left. Checking
              every 30 seconds.
            </>
          ) : (
            <>
              <span className={cn("size-1.5 shrink-0", ADMIN_TONE.ok.dot)} aria-hidden />
              Live, about {LIVE_BEHIND_SECONDS} seconds behind
            </>
          )}
        </p>
        {failed ? (
          <p className={cn("text-xs", ADMIN_TONE.danger.text)} data-testid='admin-app-live-error'>
            Could not read their session. It is tried again in{" "}
            {leftAt !== null ? "30 seconds" : "a few seconds"}.
          </p>
        ) : null}
        <ReplayStage player={live} />
      </div>
    </ConsolePanel>
  );
};
