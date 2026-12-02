import { Link } from "react-router-dom";
import { cn } from "@/libs/shadcn/utils";
import AdminOrgDetail, { type OrgPageLinks } from "@/pages/admin/AdminOrgs/AdminOrgDetail";
import { ORG_PAGES, type OrgPageId, tenantHref, workspaceHref } from "../../../tenantBrowserModel";
import type { TenantSelectionActions } from "../../../useTenantSelection";

/**
 * The pane for a selected org: its page, or the member or workspace selected under it.
 *
 * Below `lg` the Pages tier does not render, so the pages are a strip of links along the
 * top instead — the one concession to a narrow screen. Without it, every page but the
 * overview would be out of reach on a phone.
 */
export const OrgPane = ({ selection }: { selection: TenantSelectionActions }) => {
  const orgId = selection.id ?? "";
  const keep = { query: selection.query, filter: selection.filter, partner: selection.partner };
  const links: OrgPageLinks = {
    page: (page) => tenantHref({ type: "orgs", id: orgId, page, ...keep }),
    member: (userId) =>
      tenantHref({ type: "orgs", id: orgId, page: "members", item: userId, ...keep }),
    workspace: (workspaceId) => workspaceHref(orgId, workspaceId),
    selectPage: (page) => selection.selectPage(page, "pointer")
  };

  return (
    <>
      <OrgPagesStrip
        page={selection.page}
        href={links.page}
        className='lg:hidden'
        data-testid='admin-tenants-pages-strip'
      />
      <AdminOrgDetail orgId={orgId} page={selection.page} item={selection.item} links={links} />
    </>
  );
};

/** An org's pages as a row of links, for wherever the Pages tier is not on screen. */
export const OrgPagesStrip = ({
  page,
  href,
  className,
  "data-testid": testId
}: {
  page: OrgPageId;
  href: (page: OrgPageId) => string;
  className?: string;
  "data-testid"?: string;
}) => (
  <nav
    aria-label='Organization pages'
    className={cn("flex gap-1 overflow-x-auto border-b px-4 py-2", className)}
    data-testid={testId}
  >
    {ORG_PAGES.map((p) => (
      <Link
        key={p.id}
        to={href(p.id)}
        className={cn(
          "shrink-0 px-2 py-1 text-muted-foreground text-xs hover:text-foreground",
          p.id === page && "bg-row-selected text-foreground"
        )}
      >
        {p.label}
      </Link>
    ))}
  </nav>
);
