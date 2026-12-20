import { useState } from "react";
import { Button } from "@/components/ui/shadcn/button";
import { useSetFunctionAccess } from "@/hooks/api/customApps/useFunctionPauses";
import { errMessage } from "@/hooks/api/errMessage";
import type { FunctionPause, PauseScope } from "@/types/appPauses";
import { PauseDialog } from "./PauseDialog";
import { functionPauseBody, functionResumeBody } from "./pauses";

/**
 * "Pause…" or "Resume…" for one function, or for only its schedule: a read-only state
 * elsewhere on the row, and this one explicit way in. Nothing is written by the click; the
 * dialog ends in a confirm that names what will be refused or what starts again.
 *
 * `only: "schedule"` is the Schedules panel's: it pauses and resumes the schedule alone. The
 * function list's has no `only`, so a function with a schedule can choose "Everything" or
 * "Schedule only" and a pause that holds is resumed as whatever it holds.
 */
export const FunctionPauseAction = ({
  appId,
  name,
  hasSchedule,
  pause,
  only,
  testId
}: {
  appId: string;
  name: string;
  hasSchedule: boolean;
  /** The function's pause, when one holds. */
  pause: FunctionPause | null | undefined;
  only?: "schedule";
  /** `admin-app-<function|schedule>-<name>-pause`: the button, its dialog and their parts. */
  testId: string;
}) => {
  const set = useSetFunctionAccess(appId);
  const [open, setOpen] = useState(false);

  // A pause on the whole function already holds its schedule, so the schedule's own action
  // has nothing to add: it is resumed from the function.
  if (only === "schedule" && pause?.scope === "all") return null;

  const resuming = !!pause;
  const scope = scopeOf(only, pause);
  const verb = verbOf(resuming, only);

  const close = () => {
    setOpen(false);
    set.reset();
  };

  return (
    <>
      <Button
        variant='outline'
        size='sm'
        className='h-6 px-2 text-xs'
        disabled={set.isPending}
        onClick={() => setOpen(true)}
        data-testid={testId}
      >
        {verb}
      </Button>
      <PauseDialog
        open={open}
        mode={resuming ? "resume" : "pause"}
        target={{ kind: "function", name, scope }}
        scopeChoice={!resuming && !only && hasSchedule}
        reasonRequired
        pending={set.isPending}
        error={set.error ? errMessage(set.error, "Could not change the pause") : null}
        onConfirm={(choice) =>
          set.mutate(
            {
              name,
              body: resuming ? functionResumeBody() : functionPauseBody(choice, Date.now())
            },
            { onSuccess: close }
          )
        }
        onCancel={close}
        testId={`${testId}-dialog`}
      />
    </>
  );
};

const scopeOf = (
  only: "schedule" | undefined,
  pause: FunctionPause | null | undefined
): PauseScope => (only === "schedule" ? "schedule" : (pause?.scope ?? "all"));

const verbOf = (resuming: boolean, only: "schedule" | undefined): string =>
  `${resuming ? "Resume" : "Pause"}${only === "schedule" ? " schedule" : ""}…`;
