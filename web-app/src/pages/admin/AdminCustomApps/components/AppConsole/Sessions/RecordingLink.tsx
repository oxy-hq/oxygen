import { PlayCircleIcon } from "@phosphor-icons/react";
import type { ReactNode } from "react";
import { Link, useLocation } from "react-router-dom";
import type { CustomApp } from "@/types/apps";
import { consolePagePath } from "../consolePages";

/**
 * A link that opens one recording in Sessions → Recordings (`?recording=`), from
 * anywhere in the console: a survey answer, an AI finding. A real link, so it can be
 * opened in a new tab or copied.
 */
export const RecordingLink = ({
  app,
  recordingId,
  children,
  testId
}: {
  app: Pick<CustomApp, "org_slug" | "slug">;
  recordingId: string;
  /** Defaults to the start of the recording's id, which is how two links are told apart. */
  children?: ReactNode;
  testId?: string;
}) => {
  const { search } = useLocation();
  return (
    <Link
      to={consolePagePath(app, "sessions", search, { recording: recordingId })}
      title='Open this recording'
      data-testid={testId}
      className='inline-flex items-center gap-1 text-muted-foreground text-xs underline-offset-2 hover:text-foreground hover:underline focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring'
    >
      <PlayCircleIcon className='size-3 shrink-0' aria-hidden />
      {children ?? <span className='font-mono'>{recordingId.slice(0, 8)}</span>}
    </Link>
  );
};
