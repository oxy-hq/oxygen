import { ArrowSquareOutIcon, BuildingsIcon, QuestionIcon } from "@phosphor-icons/react";
import { Link } from "react-router-dom";
import { useOrgCost } from "@/hooks/api/adminObservability/useOrgCost";
import { cn } from "@/libs/shadcn/utils";
import ROUTES from "@/libs/utils/routes";
import { AdminEmptyState } from "@/pages/admin/components/AdminEmptyState";
import type { Fleet } from "@/services/api/adminObservability";
import {
  OBS_PAGES,
  type ObsPageId,
  type ObsView,
  obsHref
} from "../../../observabilityBrowserModel";
import { ObsAppsPage, ObsCostPage, ObsResourcesPage } from "./ObsConsolePages";

/**
 * One org's console, to the right of the tiers: its name, a way out to the org's own
 * page, and the selected page.
 *
 * The name comes from the rail's fleet read. Only when that read did not answer does the
 * pane ask the cost read for it — the same query the Cost page runs, so on that page it
 * costs nothing extra.
 *
 * A stale org id or a page the console does not have says so. It never redirects: the
 * columns stay up beside it, so the next org is one keypress away.
 */
export const ObsOrgPane = ({
  orgId,
  page,
  view,
  fleet
}: {
  orgId: string;
  page: ObsPageId | null;
  view: ObsView;
  fleet: Fleet | undefined;
}) => {
  const row = fleet?.rows.find((r) => r.org_id === orgId);
  const identity = useOrgCost(row ? undefined : orgId, view.days).data?.org;
  const name = row?.org_name ?? identity?.name ?? "Organization";
  const slug = row?.org_slug ?? identity?.slug ?? "";

  if (fleet && !row) {
    return (
      <AdminEmptyState
        icon={BuildingsIcon}
        title='No organization with that id.'
        description='It may have been deleted, or the link is from another deployment.'
        data-testid='admin-observability-missing-org'
      />
    );
  }

  return (
    <div className='flex min-w-0 flex-col gap-4' data-testid='admin-observability-org'>
      <div className='flex items-center justify-between gap-2'>
        <h2 className='truncate font-semibold text-md' data-testid='admin-observability-org-name'>
          {name}
        </h2>
        <Link
          to={ROUTES.ADMIN.ORG_DETAIL(orgId)}
          className='inline-flex shrink-0 items-center gap-1 text-muted-foreground text-xs hover:text-foreground hover:underline'
          data-testid='admin-observability-org-link'
        >
          Organization
          <ArrowSquareOutIcon className='size-3' aria-hidden />
        </Link>
      </div>
      <NarrowPageNav orgId={orgId} page={page} view={view} />
      <PageBody orgId={orgId} slug={slug} page={page} days={view.days} fleet={fleet} />
    </div>
  );
};

const PageBody = ({
  orgId,
  slug,
  page,
  days,
  fleet
}: {
  orgId: string;
  slug: string;
  page: ObsPageId | null;
  days: number;
  fleet: Fleet | undefined;
}) => {
  switch (page) {
    case "cost":
      return <ObsCostPage orgId={orgId} days={days} fleet={fleet} />;
    case "resources":
      return <ObsResourcesPage orgId={orgId} days={days} />;
    case "apps":
      return <ObsAppsPage orgId={orgId} orgSlug={slug} days={days} />;
    default:
      return (
        <AdminEmptyState
          icon={QuestionIcon}
          size='inline'
          title='This console has no such page.'
          data-testid='admin-observability-missing-page'
        />
      );
  }
};

/**
 * Below `lg` the tiers do not render, so the pages need another way in: the same three
 * links, in a row above the page. At `lg` and up the Pages tier is this.
 */
const NarrowPageNav = ({
  orgId,
  page,
  view
}: {
  orgId: string;
  page: ObsPageId | null;
  view: ObsView;
}) => (
  <nav aria-label='Console pages' className='flex gap-1 border-b lg:hidden'>
    {OBS_PAGES.map((p) => (
      <Link
        key={p.id}
        to={obsHref(orgId, p.id, view)}
        aria-current={p.id === page ? "page" : undefined}
        className={cn(
          "-mb-px border-transparent border-b-2 px-2 py-1.5 text-muted-foreground text-xs hover:text-foreground",
          p.id === page && "border-foreground font-medium text-foreground"
        )}
      >
        {p.label}
      </Link>
    ))}
  </nav>
);
