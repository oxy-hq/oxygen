import { CalendarDotsIcon, UsersIcon, WarningCircleIcon } from "@phosphor-icons/react";
import type { AdminWorkspaceDetail } from "@/services/api/adminTenants";
import { AdminDetailStats } from "../../../components/AdminDetailStats";
import { formatCount } from "../../../utils";
import { ageDays } from "./workspaceModel";

/** The three headline numbers under the header, and the workspace's own error if it has one. */
export const WorkspaceStats = ({ detail }: { detail: AdminWorkspaceDetail }) => {
  const lastOpenedDays = detail.last_opened_at ? ageDays(detail.last_opened_at) : null;
  const age = ageDays(detail.created_at);
  return (
    <>
      <AdminDetailStats
        items={[
          {
            label: "Members",
            value: formatCount(detail.member_count),
            sub: detail.member_count > 0 ? "direct membership" : "via org role only",
            icon: UsersIcon
          },
          {
            label: "Last opened",
            value: lastOpenedDays !== null ? `${lastOpenedDays}d` : "—",
            sub: detail.last_opened_at
              ? new Date(detail.last_opened_at).toLocaleDateString()
              : "Never opened",
            icon: CalendarDotsIcon
          },
          {
            label: "Age",
            value: formatCount(age),
            sub: `days · since ${new Date(detail.created_at).toLocaleDateString(undefined, {
              year: "numeric",
              month: "short"
            })}`,
            icon: CalendarDotsIcon
          }
        ]}
      />

      {detail.error ? (
        <div className='flex items-start gap-3 border border-destructive/40 bg-destructive/5 p-4 text-destructive text-xs'>
          <WarningCircleIcon className='mt-0.5 size-4 shrink-0' />
          <div className='space-y-0.5'>
            <div className='font-semibold'>Workspace error</div>
            <div className='text-destructive/80 text-xs'>{detail.error}</div>
          </div>
        </div>
      ) : null}
    </>
  );
};
