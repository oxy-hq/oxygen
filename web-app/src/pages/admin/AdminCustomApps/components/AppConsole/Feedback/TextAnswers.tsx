import { PRODUCTION } from "@/types/appEnvironments";
import type { CustomApp } from "@/types/apps";
import { relativeTime } from "../../AppDetail/components/Activity/relativeTime";
import { RecordingLink } from "../Sessions/RecordingLink";
import type { TextAnswer } from "./surveyStats";

/**
 * Typed answers, newest first, each with who gave it, when, on which screen, and the
 * recording it was given in when there is one: the session is where "it was slow"
 * becomes something to look at. Answers are production's, so the session opens there
 * whatever environment the console is on.
 */
export const TextAnswers = ({ app, answers }: { app: CustomApp; answers: TextAnswer[] }) => (
  <ol
    className='-mx-3 max-h-80 overflow-y-auto border-border/60 border-t'
    data-testid='admin-app-feedback-text'
  >
    {answers.map((a) => (
      <li
        key={a.id}
        className='flex flex-col gap-0.5 border-border/60 border-b px-3 py-2 text-xs last:border-b-0'
      >
        <span className='whitespace-pre-wrap break-words'>{a.text}</span>
        <span className='flex flex-wrap items-center gap-x-2 text-muted-foreground'>
          <span className='font-mono'>{a.user || "No email"}</span>
          <span title={new Date(a.at).toLocaleString()}>{relativeTime(a.at)}</span>
          {a.path ? <span className='font-mono'>{a.path}</span> : null}
          {a.recordingId ? (
            <RecordingLink
              app={app}
              recordingId={a.recordingId}
              environment={PRODUCTION}
              testId='admin-app-feedback-session'
            >
              session
            </RecordingLink>
          ) : null}
        </span>
      </li>
    ))}
  </ol>
);
