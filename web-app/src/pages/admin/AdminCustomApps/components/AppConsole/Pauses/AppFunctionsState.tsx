import { useState } from "react";
import { Button } from "@/components/ui/shadcn/button";
import {
  useFunctionsAccess,
  useSetFunctionsAccess
} from "@/hooks/api/customApps/useFunctionPauses";
import { errMessage } from "@/hooks/api/errMessage";
import { timeAgo } from "@/libs/utils/date";
import { ADMIN_TONE } from "@/pages/admin/components/adminTone";
import { countOf } from "@/pages/admin/utils";
import type { FunctionPause } from "@/types/appPauses";
import type { CustomApp } from "@/types/apps";
import { PauseDialog } from "./PauseDialog";
import { appPauseBody, appResumeBody, heldFunctions, remaining } from "./pauses";

/**
 * Whether the app's functions are running, read-only, in the console's header where an
 * operator reading the app sees it without looking for it. "Change…" is the one way in:
 * a dialog with the reason, how long, and a sentence naming what will be refused.
 *
 * The state is the server's (`GET …/functions-access`): a failed read says so rather than
 * claiming the functions are running.
 */
export const AppFunctionsState = ({ app }: { app: CustomApp }) => {
  const access = useFunctionsAccess(app.id);
  const set = useSetFunctionsAccess(app.id);
  const [open, setOpen] = useState(false);
  const now = Date.now();

  // The server's read first, the list row's fact until it answers: never a guess.
  const known = access.data?.paused ?? app.functions_paused;
  const paused = known ?? false;
  const unread = known === undefined;
  const note = access.data?.pause ?? null;
  const own = heldFunctions(access.data, now);
  const close = () => {
    setOpen(false);
    set.reset();
  };

  return (
    <span
      className='inline-flex flex-wrap items-center gap-x-2 gap-y-1'
      data-testid='admin-app-functions-state-line'
    >
      <StateLabel unread={unread} failed={access.isError} paused={paused} />
      {paused && note ? <StateNote note={note} now={now} /> : null}
      {own.length > 0 ? <OwnCount count={own.length} /> : null}
      <Button
        variant='outline'
        size='sm'
        className='h-5 px-1.5 text-xs'
        disabled={set.isPending || unread}
        onClick={() => setOpen(true)}
        data-testid='admin-app-functions-state-change'
      >
        Change…
      </Button>
      <PauseDialog
        open={open}
        mode={paused ? "resume" : "pause"}
        target={{ kind: "app", appName: app.name }}
        reasonRequired={false}
        discardChoice
        pending={set.isPending}
        error={set.error ? errMessage(set.error, "Could not change the pause") : null}
        onConfirm={(choice) =>
          set.mutate(paused ? appResumeBody(choice.discard) : appPauseBody(choice, Date.now()), {
            onSuccess: close
          })
        }
        onCancel={close}
        testId='admin-app-functions-state-dialog'
      />
    </span>
  );
};

const StateLabel = ({
  unread,
  failed,
  paused
}: {
  unread: boolean;
  failed: boolean;
  paused: boolean;
}) => {
  if (unread && failed) {
    return (
      <span
        className={ADMIN_TONE.warn.text}
        data-testid='admin-app-functions-state'
        data-state='unknown'
      >
        Couldn't read whether functions are running
      </span>
    );
  }
  if (unread) {
    return (
      <span
        className='text-muted-foreground'
        data-testid='admin-app-functions-state'
        data-state='loading'
      >
        Reading functions…
      </span>
    );
  }
  return (
    <span
      className={paused ? `font-medium ${ADMIN_TONE.warn.text}` : undefined}
      data-testid='admin-app-functions-state'
      data-state={paused ? "paused" : "running"}
    >
      {paused ? "Functions paused" : "Functions running"}
    </span>
  );
};

const StateNote = ({ note, now }: { note: FunctionPause; now: number }) => (
  <span className='min-w-0 text-muted-foreground' data-testid='admin-app-functions-state-note'>
    by {note.by} {timeAgo(note.at)}
    {note.reason ? ` · ${note.reason}` : ""} · {remaining(note.until, now)}
  </span>
);

const OwnCount = ({ count }: { count: number }) => (
  <span className='text-muted-foreground' data-testid='admin-app-functions-state-own'>
    {countOf(count, "function")} paused on {count === 1 ? "its" : "their"} own
  </span>
);
