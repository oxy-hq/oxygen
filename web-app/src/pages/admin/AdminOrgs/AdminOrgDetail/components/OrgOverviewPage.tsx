import { CurrencyDollarIcon, FolderOpenIcon, PulseIcon, UsersIcon } from "@phosphor-icons/react";
import { useAdminOrgUsage } from "@/hooks/api/adminMetrics/useAdminOrgUsage";
import type { AdminOrgDetail } from "@/services/api/adminTenants";
import { AdminDetailStats } from "../../../components/AdminDetailStats";
import { formatCount } from "../../../utils";
import type { OrgPageLinks } from "..";
import { compactInt, usd } from "../format";
import { OrgOverviewTab } from "./OrgOverviewTab";

const USAGE_DAYS = 30;

const plural = (n: number, word: string) => `${n} ${word}${n === 1 ? "" : "s"}`;

/**
 * The org's first page: four numbers, then what needs a person. Its "needs attention"
 * rows and quick links select the page they are about instead of scrolling to it.
 */
export const OrgOverviewPage = ({
  detail,
  links
}: {
  detail: AdminOrgDetail;
  links: Pick<OrgPageLinks, "selectPage" | "member" | "workspace">;
}) => {
  const usage = useAdminOrgUsage(detail.id, USAGE_DAYS);
  const owners = detail.owners.filter((m) => m.role === "owner").length;
  const admins = detail.owners.filter((m) => m.role === "admin").length;
  const ready = detail.workspaces.filter((w) => w.status === "ready").length;
  const runs = usage.data?.total.run_count ?? 0;

  return (
    <div className='space-y-6' data-testid='admin-org-page-overview'>
      <AdminDetailStats
        items={[
          {
            label: "Members",
            value: formatCount(detail.member_count),
            sub: `${plural(owners, "owner")} · ${plural(admins, "admin")}`,
            icon: UsersIcon
          },
          {
            label: "Workspaces",
            value: formatCount(detail.workspace_count),
            sub: detail.workspaces.length > 0 ? `${ready} ready` : "—",
            icon: FolderOpenIcon
          },
          {
            label: `LLM cost · ${USAGE_DAYS}d`,
            value: usage.isLoading ? "—" : usd(usage.data?.total.cost_usd ?? 0),
            sub: usage.isLoading
              ? "loading…"
              : runs > 0
                ? `${compactInt(runs)} runs`
                : "no activity",
            icon: CurrencyDollarIcon
          },
          {
            label: `Runs · ${USAGE_DAYS}d`,
            value: usage.isLoading ? "—" : compactInt(runs),
            sub: "agent runs",
            icon: PulseIcon
          }
        ]}
      />
      <OrgOverviewTab
        detail={detail}
        usage={usage.data}
        usageLoading={usage.isLoading}
        usageDays={USAGE_DAYS}
        onSelectTab={links.selectPage}
        memberHref={links.member}
        workspaceHref={links.workspace}
      />
    </div>
  );
};
