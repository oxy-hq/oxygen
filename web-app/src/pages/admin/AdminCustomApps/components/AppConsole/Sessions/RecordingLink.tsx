import { PlayCircleIcon } from "@phosphor-icons/react";
import type { ReactNode } from "react";
import { Link, useLocation } from "react-router-dom";
import { PRODUCTION } from "@/types/appEnvironments";
import type { CustomApp } from "@/types/apps";
import { consolePagePath } from "../consolePages";

/**
 * The console's query with `env` set to `environment`: production is the console's
 * default, so it is named by leaving `env` out.
 */
function withEnvironment(search: string, environment: string): URLSearchParams {
  const next = new URLSearchParams(search);
  if (environment === PRODUCTION) next.delete("env");
  else next.set("env", environment);
  return next;
}

/**
 * A link that opens one recording in Sessions → Recordings (`?recording=`), from
 * anywhere in the console: a survey answer, an AI finding. A real link, so it can be
 * opened in a new tab or copied.
 *
 * It opens in the environment the console is on, unless `environment` names the one the
 * recording was kept in: a page that reads production whatever the strip says (Feedback)
 * links there, since a production id opened under Staging is "not here".
 */
export const RecordingLink = ({
  app,
  recordingId,
  environment,
  children,
  testId
}: {
  app: Pick<CustomApp, "org_slug" | "slug">;
  recordingId: string;
  /** The environment the recording is in, when it is not the console's. */
  environment?: string;
  /** Defaults to the start of the recording's id, which is how two links are told apart. */
  children?: ReactNode;
  testId?: string;
}) => {
  const { search } = useLocation();
  const from = environment === undefined ? search : withEnvironment(search, environment);
  return (
    <Link
      to={consolePagePath(app, "sessions", from, { recording: recordingId })}
      title='Open this recording'
      data-testid={testId}
      className='inline-flex items-center gap-1 text-muted-foreground text-xs underline-offset-2 hover:text-foreground hover:underline focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring'
    >
      <PlayCircleIcon className='size-3 shrink-0' aria-hidden />
      {children ?? <span className='font-mono'>{recordingId.slice(0, 8)}</span>}
    </Link>
  );
};
