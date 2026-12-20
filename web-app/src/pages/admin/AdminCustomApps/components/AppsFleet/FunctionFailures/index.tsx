import { useMemo, useState } from "react";
import { Button } from "@/components/ui/shadcn/button";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/shadcn/toggle-group";
import { useFunctionFailures } from "@/hooks/api/customApps/useFunctionPauses";
import { AdminAsync } from "@/pages/admin/components/AdminAsync";
import { ConsolePanel } from "../../ConsolePanel";
import { FailureRow } from "./FailureRow";
import {
  emptySentence,
  FAILURE_WINDOWS,
  type FailureWindow,
  failureRange,
  headline,
  headlineParts,
  MAX_GROUPS,
  visibleGroups
} from "./failures";

/** Rows drawn before "Show more": the fleet table below is the page's job, not this list's. */
const PAGE = 5;

/**
 * Production's failing functions across the fleet, worst first: the question "is anything
 * throwing?" asked of every app at once, with a way into the one that is.
 *
 * It leads with the number. Each state is its own outcome: a read that failed is an error
 * with a Retry, never an empty list; a window with nothing says so in one line; a response
 * cut at the server's cap says so.
 */
export const FunctionFailures = ({
  scopeOrg,
  orgId
}: {
  /** The selected org's slug, or null for the whole deployment. */
  scopeOrg: string | null;
  /** That org's id when the registry has loaded one of its apps: the server narrows by it. */
  orgId: string | undefined;
}) => {
  const [windowKey, setWindowKey] = useState<FailureWindow>("24h");
  // The window ends when it was last chosen, not at every render: a moving `until` would be
  // a new query key, and a new request, each time anything re-rendered.
  const [anchor, setAnchor] = useState(() => Date.now());
  const range = useMemo(() => failureRange(windowKey, anchor), [windowKey, anchor]);
  const [visible, setVisible] = useState(PAGE);
  const failures = useFunctionFailures({ ...range, orgId: scopeOrg ? orgId : undefined });
  const serverNarrowed = !!scopeOrg && !!orgId;

  return (
    <ConsolePanel
      id='failing-functions'
      title='Failing functions'
      info="Functions that failed in production over the window, grouped by app and function, most failures first. A failure is what the pager counts: an error, a timeout, or a success that answered 5xx. A row opens that app's Functions page on the function."
      actions={
        <ToggleGroup
          type='single'
          size='sm'
          value={windowKey}
          onValueChange={(v) => {
            if (!v) return;
            setWindowKey(v as FailureWindow);
            setAnchor(Date.now());
            setVisible(PAGE);
          }}
          className='gap-0 border border-border/60 p-0.5'
          aria-label='Window'
          data-testid='admin-apps-failures-window'
        >
          {(Object.keys(FAILURE_WINDOWS) as FailureWindow[]).map((key) => (
            <ToggleGroupItem
              key={key}
              value={key}
              className='h-5 px-1.5 text-xs data-[state=on]:bg-muted'
              data-testid={`admin-apps-failures-window-${key}`}
            >
              {key === "24h" ? "24 hours" : "7 days"}
            </ToggleGroupItem>
          ))}
        </ToggleGroup>
      }
    >
      <AdminAsync
        query={failures}
        noun='the failing functions'
        rows={3}
        isEmpty={(data) => visibleGroups(data, scopeOrg).length === 0}
        empty={
          <p className='text-muted-foreground text-xs' data-testid='admin-apps-failures-empty'>
            {emptySentence(windowKey)}
          </p>
        }
      >
        {(data) => {
          const groups = visibleGroups(data, scopeOrg);
          const lead = headlineParts(headline(data, scopeOrg, serverNarrowed));
          return (
            <div className='flex flex-col gap-2' data-testid='admin-apps-failures'>
              <p
                className='flex items-baseline gap-1.5 text-xs'
                data-testid='admin-apps-failures-lead'
              >
                <span className='font-semibold text-md tabular-nums'>{lead.value}</span>
                <span className='text-muted-foreground'>{lead.rest}</span>
              </p>
              <ul className='flex flex-col'>
                {groups.slice(0, visible).map((group) => (
                  <FailureRow
                    key={`${group.app_id}:${group.function_name}`}
                    group={group}
                    showOrg={!scopeOrg}
                  />
                ))}
              </ul>
              {groups.length > visible && (
                <Button
                  variant='ghost'
                  size='sm'
                  className='h-6 w-fit px-2 text-xs'
                  onClick={() => setVisible((n) => n + PAGE)}
                  data-testid='admin-apps-failures-more'
                >
                  Show more ({groups.length - visible} left)
                </Button>
              )}
              {data.truncated && (
                <p
                  className='text-muted-foreground text-xs'
                  data-testid='admin-apps-failures-truncated'
                >
                  Showing the {MAX_GROUPS} with the most failures; more failed in this window.
                </p>
              )}
            </div>
          );
        }}
      </AdminAsync>
    </ConsolePanel>
  );
};
