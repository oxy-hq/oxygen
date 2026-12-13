import { useAppFunctions } from "@/hooks/api/customApps/useAppFunctions";
import { useAppLlmUsage } from "@/hooks/api/customApps/useAppLlmUsage";
import { AdminAsync } from "@/pages/admin/components/AdminAsync";
import { formatCount } from "@/pages/admin/utils";
import type { AppLlmUsage, CustomApp } from "@/types/apps";
import { ConsolePanel } from "../../ConsolePanel";
import { AccessControl } from "./AccessControl";
import { compactTokens, costLabel, modelsLine } from "./format";
import { UsageTable } from "./UsageTable";

const DAYS = 30;

/**
 * The model calls this app's functions made (`ctx.llm.complete`) over the last 30
 * days, and the control that pauses them. Counts and names only: nothing here, or
 * in the table behind it, holds a prompt or an answer. Not one environment's, so
 * the rows say which environment each call came from.
 *
 * Absent unless there is something to manage: a function declares the capability,
 * a function called the model in the window, the app is paused, or the functions
 * list could not be read. The functions list is the Functions panel's own query,
 * so it costs no request.
 */
export const ModelCallsPanel = ({ app, environment }: { app: CustomApp; environment?: string }) => {
  const usage = useAppLlmUsage(app.id, DAYS);
  const functions = useAppFunctions(app.id, environment);
  // A functions list that failed has not said "no function declares it": only
  // an answer hides the panel.
  const declares = functions.isError || (functions.data?.some((fn) => fn.llm) ?? false);
  const nothingToManage = usage.isPending || (usage.data?.total.calls === 0 && !usage.data.paused);
  if (!declares && nothingToManage) return null;
  return (
    <ConsolePanel
      id='model-calls'
      title='Model calls'
      info="Calls this app's functions made to the workspace's model with ctx.llm.complete, by day. Counts only; prompts and answers are never stored."
    >
      <AdminAsync query={usage} noun="this app's model calls" rows={3}>
        {(data) => (
          <div className='flex flex-col gap-3' data-testid='apps-console-model-calls'>
            <AccessControl appId={app.id} paused={data.paused} />
            <Body usage={data} />
          </div>
        )}
      </AdminAsync>
    </ConsolePanel>
  );
};

const Body = ({ usage }: { usage: AppLlmUsage }) => {
  const t = usage.total;
  if (t.calls === 0) {
    return (
      <p className='text-muted-foreground text-xs' data-testid='model-calls-empty'>
        No model calls in the last {usage.days} days.
      </p>
    );
  }
  return (
    <>
      <p className='text-muted-foreground text-xs'>
        <span data-testid='model-calls-total-calls'>{formatCount(t.calls)}</span> calls ·{" "}
        <span data-testid='model-calls-total-failed'>{formatCount(t.failed_calls)}</span> failed ·{" "}
        <span data-testid='model-calls-total-tokens'>
          {compactTokens(t.input_tokens, t.output_tokens)}
        </span>{" "}
        tokens ·{" "}
        <span data-testid='model-calls-total-cost'>
          {t.cost_usd === null ? costLabel(null) : `est. ${costLabel(t.cost_usd)}`}
        </span>
      </p>
      <UsageTable rows={usage.by_function} />
      <p className='text-muted-foreground text-xs' data-testid='model-calls-models'>
        {modelsLine(usage.by_model)}
      </p>
    </>
  );
};
