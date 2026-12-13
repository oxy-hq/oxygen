import { useState } from "react";
import { Button } from "@/components/ui/shadcn/button";
import { useSetAppLlmAccess } from "@/hooks/api/customApps/useAppLlmUsage";
import { errMessage } from "@/hooks/api/errMessage";
import { ADMIN_TONE } from "@/pages/admin/components/adminTone";
import { LifecycleConfirm } from "../../AppLifecycle";

const PAUSE_COPY = {
  title: "Pause model calls?",
  description:
    "This app's functions that call the model will fail with LlmPaused until someone resumes them. This holds in every environment.",
  confirm: "Pause"
};

const RESUME_COPY = {
  title: "Resume model calls?",
  description:
    "This app's functions may call the workspace's model again, in every environment. They will spend the org's key.",
  confirm: "Resume"
};

/**
 * States whether the app's model calls are allowed or paused, read-only, with an
 * explicit way in. Both directions end in a confirm that names the effect; nothing
 * is written by one click. A failed change leaves the state where it was and says why.
 */
export const AccessControl = ({ appId, paused }: { appId: string; paused: boolean }) => {
  const set = useSetAppLlmAccess(appId);
  const [asking, setAsking] = useState(false);
  return (
    <div className='flex flex-col gap-1'>
      <div className='flex items-center gap-2'>
        <span
          className={`text-xs ${paused ? ADMIN_TONE.warn.text : ""}`}
          data-testid='model-calls-state'
        >
          {paused ? "Paused" : "Allowed"}
        </span>
        <Button
          variant='outline'
          size='sm'
          disabled={set.isPending}
          onClick={() => setAsking(true)}
          data-testid='model-calls-change'
        >
          {paused ? "Resume…" : "Pause…"}
        </Button>
      </div>
      {set.error ? (
        <p className={`${ADMIN_TONE.danger.text} text-xs`} data-testid='model-calls-error'>
          {errMessage(set.error, "Could not change model calls")}
        </p>
      ) : null}
      <LifecycleConfirm
        testId={paused ? "model-calls-resume-confirm" : "model-calls-pause-confirm"}
        copy={asking ? (paused ? RESUME_COPY : PAUSE_COPY) : null}
        pending={set.isPending}
        onConfirm={() => {
          set.mutate(!paused);
          setAsking(false);
        }}
        onCancel={() => setAsking(false)}
      />
    </div>
  );
};
