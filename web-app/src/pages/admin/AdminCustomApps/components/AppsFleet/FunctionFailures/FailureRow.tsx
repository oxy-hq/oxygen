import { Link } from "react-router-dom";
import { ADMIN_TONE } from "@/pages/admin/components/adminTone";
import { formatCount } from "@/pages/admin/utils";
import type { FunctionFailureGroup } from "@/types/appPauses";
import { relativeTime } from "../../AppDetail/components/Activity/relativeTime";
import { ClampedError } from "./ClampedError";
import { failureHref, groupKey, pausedBy } from "./failures";

/**
 * One failing function: which app and function, how many failures, when the last one
 * was, what kinds, and the newest error. The name is the link (to that app's Functions page
 * with the function open); the error is its own control, so reading all of it never leaves.
 */
export const FailureRow = ({
  group,
  showOrg
}: {
  group: FunctionFailureGroup;
  /** Name the org: when the fleet is not already narrowed to one. */
  showOrg: boolean;
}) => {
  const key = groupKey(group);
  const paused = pausedBy(group);
  const href = failureHref(group);
  const names = (
    <>
      <span className='truncate font-medium'>{group.app_name}</span>
      {showOrg && group.org_name && (
        <span className='truncate text-muted-foreground'>{group.org_name}</span>
      )}
      <span className='truncate font-mono'>{group.function_name}</span>
    </>
  );
  return (
    <li
      className='flex flex-col gap-1 border-border/40 border-b py-2 last:border-b-0'
      data-testid={`admin-apps-failure-${key}`}
    >
      <div className='flex flex-wrap items-baseline gap-x-3 gap-y-1 text-xs'>
        {href ? (
          <Link
            to={href}
            className='flex min-w-0 items-baseline gap-2 hover:underline'
            data-testid={`admin-apps-failure-${key}-open`}
          >
            {names}
          </Link>
        ) : (
          <span className='flex min-w-0 items-baseline gap-2'>{names}</span>
        )}
        {paused ? <PausedBadge keyId={key} paused={paused} /> : null}
        <span
          className={`ml-auto shrink-0 tabular-nums ${ADMIN_TONE.danger.text}`}
          title={`${formatCount(group.fingerprints)} distinct ${group.fingerprints === 1 ? "error" : "errors"}`}
          data-testid={`admin-apps-failure-${key}-count`}
        >
          {formatCount(group.failures)} {group.failures === 1 ? "failure" : "failures"}
        </span>
        <span
          className='shrink-0 text-muted-foreground'
          title={new Date(group.last_failed_at).toLocaleString()}
          data-testid={`admin-apps-failure-${key}-last`}
        >
          last {relativeTime(group.last_failed_at)}
        </span>
        {group.kinds.length > 0 && (
          <span
            className='shrink-0 font-mono text-muted-foreground'
            data-testid={`admin-apps-failure-${key}-kinds`}
          >
            {group.kinds.join(", ")}
          </span>
        )}
      </div>
      {group.sample_error && (
        <ClampedError text={group.sample_error} data-testid={`admin-apps-failure-${key}-error`} />
      )}
    </li>
  );
};

const PausedBadge = ({ keyId, paused }: { keyId: string; paused: "app" | "function" }) => (
  <span
    className={`shrink-0 font-medium ${ADMIN_TONE.warn.text}`}
    title={paused === "app" ? "The app's functions are paused." : "This function is paused."}
    data-testid={`admin-apps-failure-${keyId}-paused`}
    data-paused-by={paused}
  >
    {paused === "app" ? "app paused" : "paused"}
  </span>
);
