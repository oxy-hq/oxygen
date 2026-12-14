import { ProhibitIcon } from "@phosphor-icons/react";
import { Skeleton } from "@/components/ui/shadcn/skeleton";
import { isReplayGone, useAppReplay } from "@/hooks/api/customApps/useAppReplays";
import { AdminAsync } from "@/pages/admin/components/AdminAsync";
import { AdminEmptyState } from "@/pages/admin/components/AdminEmptyState";
import type { CustomApp } from "@/types/apps";
import { environmentLabel } from "../../AppDetail/components/Secrets/environmentLabel";
import type { Scope } from "../pages/layout";
import { SessionReplay } from "./SessionReplay";

/**
 * One selected session: its recording read whole, then played. Loaded lazily from the
 * Sessions page, since it is what brings rrweb in.
 */
export const SessionDetail = ({
  app,
  environment,
  scope,
  recordingId,
  onDeleted
}: {
  app: CustomApp;
  environment: string;
  scope: Scope;
  recordingId: string;
  onDeleted: () => void;
}) => {
  const recording = useAppReplay(app.org_slug, app.slug, recordingId, environment);

  if (isReplayGone(recording.error)) {
    return (
      <AdminEmptyState
        size='inline'
        icon={ProhibitIcon}
        title='This recording is not here.'
        description={`It may have been deleted, or it was recorded in another environment than ${environmentLabel(environment).toLowerCase()}.`}
        data-testid='admin-app-session-gone'
      />
    );
  }
  return (
    <AdminAsync
      query={recording}
      noun='this recording'
      skeleton={<Skeleton className='h-96 w-full' />}
    >
      {(data) =>
        // rrweb needs two events to play anything: a page and something after it.
        data.events.length < 2 ? (
          <AdminEmptyState
            size='inline'
            icon={ProhibitIcon}
            title='Too little of this session was recorded to play it.'
            data-testid='admin-app-session-too-short'
          />
        ) : (
          <SessionReplay
            app={app}
            environment={environment}
            recording={data}
            scope={scope}
            onDeleted={onDeleted}
          />
        )
      }
    </AdminAsync>
  );
};
