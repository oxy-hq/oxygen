import { CaretRightIcon } from "@phosphor-icons/react";
import { useId, useState } from "react";
import { toast } from "sonner";
import { useInvocationCalls } from "@/hooks/api/customApps/useAppFunctions";
import { cn } from "@/libs/shadcn/utils";
import { ADMIN_TONE } from "@/pages/admin/components/adminTone";
import type { FunctionInvocation } from "@/types/apps";
import { CallerCell, ErrorKindCell, FunctionCell, ModeCell, StatusCell } from "./InvocationCells";
import { InvocationDetail } from "./InvocationDetail";
import { invocationBrief } from "./invocationBrief";
import { callerText } from "./invocationCaller";

/** Who the brief is about: the app's id and the slugs its `oxyc api` reads take. */
export interface AppRef {
  id: string;
  org_slug: string;
  slug: string;
}

/** One invocation in a function's history, or in the app-wide explorer
 *  (`showFunction`). The whole line toggles its call waterfall, which is fetched
 *  only once opened. */
export const InvocationRow = ({
  appId,
  iv,
  fn,
  appRef,
  showFunction = false
}: {
  appId: string;
  iv: FunctionInvocation;
  /** The function's name, for the brief. Defaults to the row's own `function_name`. */
  fn?: string;
  /** When given, a failed row offers "Copy for an agent". */
  appRef?: AppRef;
  /** Name the function on the line: for a list of every function's invocations. */
  showFunction?: boolean;
}) => {
  const [open, setOpen] = useState(false);
  const callsId = useId();
  const fnName = fn ?? iv.function_name;
  // The same query (and cache entry) as the waterfall below, enabled with it, so the
  // brief carries the failed calls once the row is open and costs no extra request.
  const calls = useInvocationCalls(appId, iv.id, open);
  const caller = callerText(iv.caller);
  const copyBrief = async () => {
    if (!appRef || !fnName) return;
    try {
      await navigator.clipboard.writeText(invocationBrief(appRef, fnName, iv, calls.data));
      toast.success("Invocation copied");
    } catch (err) {
      console.error("Could not copy the invocation", err);
      toast.error("Could not copy the invocation");
    }
  };
  return (
    <li
      className='border-border/40 border-b last:border-b-0'
      data-testid='admin-app-invocation-row'
    >
      <button
        type='button'
        aria-expanded={open}
        aria-controls={callsId}
        onClick={() => setOpen((was) => !was)}
        className='flex w-full items-center gap-2 py-1 text-left text-xs hover:bg-muted/40'
        data-testid='admin-app-invocation-toggle'
      >
        <CaretRightIcon
          className={cn(
            "size-3 shrink-0 text-muted-foreground transition-transform",
            open && "rotate-90"
          )}
          aria-hidden
        />
        <StatusCell iv={iv} />
        {showFunction && <FunctionCell name={iv.function_name} />}
        <ModeCell iv={iv} />
        <CallerCell caller={caller} />
        <span className='w-14 shrink-0 text-muted-foreground'>
          {iv.duration_ms != null ? formatMs(iv.duration_ms) : "—"}
        </span>
        <span
          className='shrink-0 text-muted-foreground'
          title={new Date(iv.created_at).toLocaleString()}
        >
          {timeAgo(iv.created_at)}
        </span>
        <ErrorKindCell iv={iv} />
        {iv.error && (
          <span className={cn("truncate", ADMIN_TONE.danger.text)} title={iv.error}>
            {iv.error}
          </span>
        )}
      </button>
      {open && (
        <InvocationDetail
          id={callsId}
          appId={appId}
          iv={iv}
          canCopy={!!appRef && !!fnName}
          onCopy={copyBrief}
        />
      )}
    </li>
  );
};

const formatMs = (ms: number): string => (ms < 1000 ? `${ms}ms` : `${(ms / 1000).toFixed(1)}s`);

const RTF = new Intl.RelativeTimeFormat("en", { numeric: "auto" });
const UNITS: [Intl.RelativeTimeFormatUnit, number][] = [
  ["day", 86_400_000],
  ["hour", 3_600_000],
  ["minute", 60_000],
  ["second", 1_000]
];
function timeAgo(iso: string): string {
  const ms = new Date(iso).getTime();
  if (Number.isNaN(ms)) return "";
  const diff = ms - Date.now();
  for (const [unit, per] of UNITS) {
    if (Math.abs(diff) >= per || unit === "second") return RTF.format(Math.round(diff / per), unit);
  }
  return "";
}
