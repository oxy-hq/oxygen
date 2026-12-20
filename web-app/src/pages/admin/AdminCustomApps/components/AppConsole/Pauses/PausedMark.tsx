import { AdminInfo } from "@/pages/admin/components/AdminInfo";
import { ADMIN_TONE } from "@/pages/admin/components/adminTone";
import type { FunctionPause } from "@/types/appPauses";
import { remaining } from "./pauses";

/**
 * "paused" on a row, with who, when, why and until behind an ⓘ. A word and a tone, never
 * colour alone; the detail is one hover away rather than a line on every paused row.
 * `scope: "schedule"` says so, because the function itself still runs.
 */
export const PausedMark = ({
  pause,
  now = Date.now(),
  "data-testid": testId
}: {
  pause: FunctionPause;
  now?: number;
  "data-testid": string;
}) => (
  <span
    className={`inline-flex shrink-0 items-center gap-1 font-medium text-xs ${ADMIN_TONE.warn.text}`}
    data-testid={testId}
    data-scope={pause.scope}
  >
    {pause.scope === "schedule" ? "schedule paused" : "paused"}
    <AdminInfo data-testid={`${testId}-info`}>
      <PauseFacts pause={pause} now={now} />
    </AdminInfo>
  </span>
);

/** Who paused it, when, why and for how long. */
export const PauseFacts = ({ pause, now }: { pause: FunctionPause; now: number }) => (
  <span className='flex flex-col gap-0.5'>
    <span>
      Paused by {pause.by || "unknown"} on {new Date(pause.at).toLocaleString()}.
    </span>
    {pause.reason ? <span>Reason: {pause.reason}</span> : null}
    <span>Ends: {endsAt(pause.until, now)}.</span>
  </span>
);

const endsAt = (until: string | null, now: number): string =>
  until
    ? `${new Date(until).toLocaleString()} (${remaining(until, now)})`
    : "when someone resumes it";
