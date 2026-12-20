import { useAdminOrgDetail } from "@/hooks/api/adminTenants/useAdminOrgs";
import AdminUserDetail from "@/pages/admin/AdminUsers/AdminUserDetail";
import AdminWorkspaceDetail from "@/pages/admin/AdminWorkspaces/AdminWorkspaceDetail";
import { OltpTenantPanel } from "@/pages/admin/components/OltpTenantPanel";
import type { AdminOrgDetail as OrgDetail } from "@/services/api/adminTenants";
import { AdminAsync } from "../../components/AdminAsync";
import { AdminSectionLabel } from "../../components/AdminSectionLabel";
import { OrgActivityTab } from "./components/OrgActivityTab";
import { OrgCompilesTab } from "./components/OrgCompilesTab";
import { OrgHeader } from "./components/OrgHeader";
import { OrgMembersPage, OrgWorkspacesPage } from "./components/OrgListPages";
import { OrgOverviewPage } from "./components/OrgOverviewPage";
import { OrgRolesPage } from "./components/OrgRoles";
import { OrgSettingsPage } from "./components/OrgSettingsPage";
import type { OrgTabId } from "./tabs";

/** Where the pane's links go, so the page never builds a browser URL itself. */
export interface OrgPageLinks {
  page: (page: OrgTabId) => string;
  member: (userId: string) => string;
  workspace: (workspaceId: string) => string;
  selectPage: (page: OrgTabId) => void;
}

/**
 * One page of an organization — the **Tenant 360**, one page at a time — as the tenants
 * browser's pane draws it.
 *
 * It was one scrolling page of seven sections, 1,376px tall, reached by `?section=`
 * scroll anchors. Each section is now a page of its own, selected from the Pages tier
 * beside it, so moving from one org's Compiles to the next org's Compiles is one ↓ in
 * the Organizations tier rather than a scroll, a search and another scroll.
 *
 * Under Members and Workspaces a selected `item` is a member or a workspace, drawn by
 * the user and workspace detail pages in their embedded form — the same pages, not a
 * second copy of them.
 */
export default function AdminOrgDetail({
  orgId,
  page,
  item,
  links
}: {
  orgId: string;
  page: OrgTabId;
  item: string | null;
  links: OrgPageLinks;
}) {
  const org = useAdminOrgDetail(orgId);

  // An item is its own page with its own header; the org's header would name the wrong
  // thing above it. The path bar keeps the org on screen.
  if (item && page === "members") return <AdminUserDetail userId={item} embedded />;
  if (item && page === "workspaces") return <AdminWorkspaceDetail workspaceId={item} embedded />;

  // Nothing below renders without the org, so the gate is the whole pane. `AdminAsync`
  // tells a failed fetch from a slow one and offers a Retry.
  const detail = org.data;
  if (!detail) {
    return (
      <div className='p-6'>
        <AdminAsync query={org} noun='this organization' rows={4}>
          {() => null}
        </AdminAsync>
      </div>
    );
  }

  return (
    <div className='space-y-6 p-6' data-testid='admin-org-detail'>
      <OrgHeader detail={detail} />
      <OrgPageBody detail={detail} page={page} links={links} />
    </div>
  );
}

const OrgPageBody = ({
  detail,
  page,
  links
}: {
  detail: OrgDetail;
  page: OrgTabId;
  links: OrgPageLinks;
}) => {
  switch (page) {
    case "members":
      return <OrgMembersPage detail={detail} itemHref={links.member} />;
    case "workspaces":
      return <OrgWorkspacesPage detail={detail} itemHref={links.workspace} />;
    case "roles":
      return <OrgRolesPage detail={detail} memberHref={links.member} />;
    case "activity":
      return (
        <section className='space-y-3' data-testid='admin-org-page-activity'>
          <AdminSectionLabel>Activity</AdminSectionLabel>
          <OrgActivityTab orgId={detail.id} />
        </section>
      );
    case "compiles":
      return (
        <section className='space-y-3' data-testid='admin-org-page-compiles'>
          <AdminSectionLabel>Compiles</AdminSectionLabel>
          <OrgCompilesTab
            orgId={detail.id}
            workspaceNames={Object.fromEntries(detail.workspaces.map((w) => [w.id, w.name]))}
          />
        </section>
      );
    case "oltp":
      return (
        <section className='space-y-3' data-testid='admin-org-page-oltp'>
          <AdminSectionLabel>OLTP database</AdminSectionLabel>
          <OltpTenantPanel orgId={detail.id} />
        </section>
      );
    case "settings":
      return <OrgSettingsPage detail={detail} />;
    default:
      return <OrgOverviewPage detail={detail} links={links} />;
  }
};
