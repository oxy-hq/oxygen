import { BuildingsIcon, CalendarDotsIcon, FolderOpenIcon } from "@phosphor-icons/react";
import type { AdminUserDetail } from "@/services/api/adminTenants";
import { AdminDetailStats } from "../../../components/AdminDetailStats";
import { ageDays, relativeDays } from "./userModel";

/** Organizations, workspaces and last login, as three numbers. */
export const UserStats = ({ detail }: { detail: AdminUserDetail }) => (
  <AdminDetailStats
    items={[
      {
        label: "Organizations",
        value: detail.org_memberships.length.toLocaleString(),
        sub: `${detail.org_memberships.filter((m) => m.role === "owner").length} as owner`,
        icon: BuildingsIcon
      },
      {
        label: "Workspaces",
        value: detail.workspace_memberships.length.toLocaleString(),
        sub: detail.workspace_memberships.length > 0 ? "direct membership" : "via org role only",
        icon: FolderOpenIcon
      },
      {
        label: "Last login",
        value:
          detail.last_login_at && ageDays(detail.last_login_at) < 365
            ? `${ageDays(detail.last_login_at)}d`
            : "—",
        sub: detail.last_login_at ? relativeDays(detail.last_login_at) : "Never signed in",
        icon: CalendarDotsIcon
      }
    ]}
  />
);
