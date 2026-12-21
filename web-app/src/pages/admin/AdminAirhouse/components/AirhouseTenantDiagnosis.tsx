import { BugIcon } from "@phosphor-icons/react";
import { useState } from "react";
import { toast } from "sonner";
import {
  airhouseErrorMessage,
  airhouseErrorStatus,
  useAirhouseDiagnosis,
  useSetAirhouseDiagnosis
} from "@/hooks/api/airhouse/useAdminAirhouse";
import type { AirhouseFleetRow } from "@/services/api/airhouseAdmin";
import { ExpandableText } from "../../AdminAirhouseStats/components/ExpandableText";
import {
  type Diagnosis,
  failureOf,
  offNotice,
  podLine,
  stateCopy,
  untilText,
  whereLogsGo
} from "../diagnosisModel";
import { DiagnosisDialog } from "./DiagnosisDialog";

const buttonClass =
  "inline-flex items-center gap-1 border px-2 py-1 text-xs outline-none transition-colors hover:bg-accent focus-visible:ring-2 focus-visible:ring-ring/50 disabled:opacity-50";

const TONE_CLASS = {
  problem: "text-destructive",
  ok: "text-foreground",
  quiet: "text-muted-foreground"
} as const;

const Actions = ({
  data,
  busy,
  onOff,
  onOn
}: {
  data: Diagnosis | undefined;
  busy: boolean;
  onOff: () => void;
  onOn: () => void;
}) => (
  <div className='flex items-center gap-2'>
    {data?.state === "on" && (
      <button
        type='button'
        onClick={onOff}
        disabled={busy}
        className={buttonClass}
        data-testid='admin-airhouse-diagnosis-off'
      >
        Turn off
      </button>
    )}
    <button
      type='button'
      onClick={onOn}
      disabled={!data}
      className={buttonClass}
      data-testid='admin-airhouse-diagnosis-on'
    >
      <BugIcon className='size-3' />
      {data?.state === "on" ? "Restart" : "Turn on"}
    </button>
  </div>
);

const ReadError = ({
  error,
  fetching,
  onRetry
}: {
  error: unknown;
  fetching: boolean;
  onRetry: () => void;
}) => (
  <div
    className='flex flex-col gap-1 text-destructive'
    role='alert'
    data-testid='admin-airhouse-diagnosis-error'
    data-failure={failureOf(airhouseErrorStatus(error))}
  >
    <ExpandableText text={airhouseErrorMessage(error, "Could not read the diagnosis logs.")} />
    <div>
      <button
        type='button'
        onClick={onRetry}
        disabled={fetching}
        className={buttonClass}
        data-testid='admin-airhouse-diagnosis-retry'
      >
        Try again
      </button>
    </div>
  </div>
);

const PodMessages = ({ data }: { data: Diagnosis }) => (
  <>
    {data.pods
      .filter((p) => p.message)
      .map((p) => (
        <div
          key={p.pod_address}
          className='text-muted-foreground'
          data-testid='admin-airhouse-diagnosis-pod-message'
        >
          <ExpandableText text={`${p.pod}: ${p.message}`} />
        </div>
      ))}
    {(data.pool_errors ?? []).map((e) => (
      <div key={e} className='text-muted-foreground'>
        <ExpandableText text={e} />
      </div>
    ))}
  </>
);

const Report = ({ data }: { data: Diagnosis }) => {
  const copy = stateCopy(data.state);
  const until = data.state === "on" ? untilText(data) : null;
  return (
    <div className='flex min-w-0 flex-col gap-1 text-xs'>
      <p
        className={TONE_CLASS[copy.tone]}
        data-testid='admin-airhouse-diagnosis-state'
        data-state={data.state}
      >
        {copy.text}
        {until ? <span data-testid='admin-airhouse-diagnosis-until'>{`, ${until}`}</span> : null}
      </p>
      {data.pods.length > 0 && (
        <p className='text-muted-foreground' data-testid='admin-airhouse-diagnosis-pods'>
          {podLine(data.pods)}
        </p>
      )}
      <PodMessages data={data} />
      <p className='text-muted-foreground' data-testid='admin-airhouse-diagnosis-where'>
        {whereLogsGo(data.log_target)}
      </p>
    </div>
  );
};

/**
 * One warehouse's diagnosis logs: whether the engine is writing structured logs for it,
 * until when, and the controls to turn them on for a few minutes or off.
 *
 * Every refusal is a sentence, as the limits panel's are: an engine that cannot do this,
 * a tenant that is idle, a pod with no token and a pod that is down each say what they
 * are, and the control stays where it is so "not here" is never read as "not allowed".
 */
export const AirhouseTenantDiagnosis = ({ row }: { row: AirhouseFleetRow }) => {
  const [turningOn, setTurningOn] = useState(false);
  const diagnosis = useAirhouseDiagnosis(row.workspace_id);
  const set = useSetAirhouseDiagnosis(row.workspace_id);
  const data = diagnosis.data;

  const turnOff = async () => {
    try {
      const notice = offNotice((await set.mutateAsync({ on: false })).state);
      if (notice.ok) toast.success(`Diagnosis logs off for ${row.workspace_name}`);
      else toast.error(notice.text);
    } catch (err) {
      toast.error(airhouseErrorMessage(err, "Could not turn the logs off."));
    }
  };

  return (
    <section
      className='flex min-w-0 flex-col gap-2 border-t pt-3'
      data-testid='admin-airhouse-diagnosis'
    >
      <div className='flex items-center justify-between gap-2'>
        <h3 className='font-semibold text-xs text-muted-foreground uppercase tracking-eyebrow'>
          Diagnosis logs
        </h3>
        <Actions
          data={data}
          busy={set.isPending}
          onOff={() => void turnOff()}
          onOn={() => setTurningOn(true)}
        />
      </div>

      {diagnosis.isPending && (
        <p className='text-muted-foreground text-xs' data-testid='admin-airhouse-diagnosis-loading'>
          Reading…
        </p>
      )}
      {diagnosis.isError && (
        <ReadError
          error={diagnosis.error}
          fetching={diagnosis.isFetching}
          onRetry={() => void diagnosis.refetch()}
        />
      )}
      {data && <Report data={data} />}

      {turningOn && data && (
        <DiagnosisDialog
          workspaceId={row.workspace_id}
          workspaceName={row.workspace_name}
          current={data}
          onClose={() => setTurningOn(false)}
        />
      )}
    </section>
  );
};
