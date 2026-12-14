import { SignOutIcon } from "@phosphor-icons/react";
import { useEffect, useRef, useState } from "react";
import { Button } from "@/components/ui/shadcn/button";
import { useLiveReplayFeed } from "@/hooks/api/customApps/useAppLiveReplays";
import { cn } from "@/libs/shadcn/utils";
import { timeAgo } from "@/libs/utils/date";
import { ADMIN_TONE } from "@/pages/admin/components/adminTone";
import type { LiveViewer } from "@/services/api/appReplays";
import type { CustomApp } from "@/types/apps";
import { ConsolePanel } from "../../../ConsolePanel";
import type { Scope } from "../../pages/layout";
import { ReplayStage } from "../ReplayStage";
import { personLabel } from "../SessionList";
import { hasLeft, LIVE_BEHIND_SECONDS } from "./live";
import { useLiveReplayer } from "./useLiveReplayer";

/**
 * Watching one person as they use the app: their recording read once, then the chunks
 * that arrive every few seconds, played as they come. It stops asking once nothing new
 * has come for a minute and a half, and says they left.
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
  const [leftAt, setLeftAt] = useState<number | null>(null);
  const feed = useLiveReplayFeed(app.org_slug, app.slug, viewer.recordingId, environment, {
    watch,
    enabled: leftAt === null
  });
  const live = useLiveReplayer();
  const { push } = live;
  const lastNewAt = useRef(Date.now());

  useEffect(() => {
    const batch = feed.data;
    if (!batch) return;
    if (batch.events.length > 0) {
      push(batch.events);
      lastNewAt.current = Date.now();
    } else if (hasLeft(lastNewAt.current, Date.now())) {
      setLeftAt(lastNewAt.current);
    }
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
              Left the app {timeAgo(new Date(leftAt).toISOString())}.
            </>
          ) : (
            <>
              <span className={cn("size-1.5 shrink-0", ADMIN_TONE.ok.dot)} aria-hidden />
              Live, about {LIVE_BEHIND_SECONDS} seconds behind
            </>
          )}
        </p>
        {feed.isError ? (
          <p className={cn("text-xs", ADMIN_TONE.danger.text)} data-testid='admin-app-live-error'>
            Could not read their session. It is tried again in a few seconds.
          </p>
        ) : null}
        <ReplayStage player={live} />
      </div>
    </ConsolePanel>
  );
};
