import { cn } from "@/libs/shadcn/utils";
import { ADMIN_TONE } from "@/pages/admin/components/adminTone";
import type { FunctionInvocation } from "@/types/apps";
import type { CallerText } from "./invocationCaller";

/** Tooltip on a `success` the platform counted as a failure. */
const FAILED_SUCCESS_HINT =
  "Returned without throwing, but the platform counted it as a failure — it answered 5xx or caught a failed ctx call.";

/** The status word's tone. A `success` that answered 5xx or caught a failed
 *  ctx call is a failure to the pager; showing it green is how a week of
 *  refused writes looked fine. Anything else the platform did not count as a
 *  failure (a cancel, a shed) is muted, not red. */
function invocationTone(iv: Pick<FunctionInvocation, "status" | "failed">): string {
  if (iv.status === "success") return iv.failed ? ADMIN_TONE.danger.text : ADMIN_TONE.ok.text;
  if (iv.status === "running") return ADMIN_TONE.info.text;
  return iv.failed ? ADMIN_TONE.danger.text : ADMIN_TONE.muted.text;
}

const statusWord = (iv: Pick<FunctionInvocation, "status" | "failed" | "result_status">) => {
  if (iv.status !== "success" || !iv.failed) return iv.status;
  return `failed${iv.result_status != null ? ` · ${iv.result_status}` : ""}`;
};

/** Wide enough for "failed · 500", so every row's columns line up. */
export const StatusCell = ({ iv }: { iv: FunctionInvocation }) => (
  <span
    className={cn("w-20 shrink-0 font-medium", invocationTone(iv))}
    title={iv.status === "success" && iv.failed ? FAILED_SUCCESS_HINT : undefined}
  >
    {statusWord(iv)}
  </span>
);

export const FunctionCell = ({ name }: { name: FunctionInvocation["function_name"] }) => (
  <span
    className='w-36 shrink-0 truncate font-mono'
    title={name}
    data-testid='admin-app-invocation-function'
  >
    {name ?? "—"}
  </span>
);

export const ModeCell = ({ iv }: { iv: FunctionInvocation }) => (
  <span
    className='w-16 shrink-0 text-muted-foreground'
    title={iv.parent_invocation_id ? `called by ${iv.parent_invocation_id}` : undefined}
    data-testid='admin-app-invocation-mode'
  >
    {iv.mode}
  </span>
);

/** Who made the call; absent for a server that predates the field. */
export const CallerCell = ({ caller }: { caller: CallerText | "none" | null }) => {
  if (!caller) return null;
  const none = caller === "none";
  return (
    <span
      className='w-32 shrink-0 truncate text-muted-foreground'
      title={none ? "No caller recorded" : caller.text}
      data-testid='admin-app-invocation-caller'
      data-caller-kind={none ? "none" : caller.kind}
    >
      {none ? (
        "—"
      ) : (
        <>
          <span className='text-subtle-foreground'>{caller.kind}</span>
          {caller.label ? ` · ${caller.label}` : ""}
        </>
      )}
    </span>
  );
};

export const ErrorKindCell = ({ iv }: { iv: FunctionInvocation }) => {
  if (!iv.failed || !iv.error_kind) return null;
  return (
    <span
      className={cn("shrink-0 font-mono", ADMIN_TONE.danger.text)}
      data-testid='admin-app-invocation-error-kind'
    >
      {iv.error_kind}
    </span>
  );
};
