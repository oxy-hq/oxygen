import { Navigate, useLocation, useNavigate, useParams } from "react-router-dom";
import { useAdminWorkspaceDetail } from "@/hooks/api/adminTenants/useAdminWorkspaces";
import useCurrentUser from "@/hooks/api/users/useCurrentUser";
import ROUTES from "@/libs/utils/routes";
import AdminOrgDetail, { type OrgPageLinks } from "@/pages/admin/AdminOrgs/AdminOrgDetail";
import AdminUserDetail from "@/pages/admin/AdminUsers/AdminUserDetail";
import AdminWorkspaceDetail from "@/pages/admin/AdminWorkspaces/AdminWorkspaceDetail";
import { AdminAsync } from "../components/AdminAsync";
import { OrgPagesStrip } from "./components/TenantBrowser/components/OrgPane";
import {
  legacyOrgHref,
  legacyUserHref,
  orgPageFrom,
  reachesTenantsBrowser,
  standaloneOrgPageHref,
  workspaceHref
} from "./tenantBrowserModel";

/**
 * The org, user and workspace pages each had a route of their own, and links point at
 * them: the ⌘K palette, the console home's findings, workspace health, the Catalog,
 * OLTP and Airhouse browsers, the Monday email. They now land in the tenants browser,
 * on the same thing, rather than breaking.
 *
 * **Only for someone who can be in the browser** (`reachesTenantsBrowser`). Everyone
 * else — an App Operator following a workspace link from an app's access pane — gets
 * the page itself, as before, rather than a redirect the layout guard bounces.
 */
function useReachesTenants(): boolean | null {
  const { data: user } = useCurrentUser();
  if (!user) return null;
  return reachesTenantsBrowser({
    isOwner: user.is_owner ?? false,
    capabilities: user.platform_capabilities ?? []
  });
}

/** `/admin/orgs/:orgId` (with `?section=` or `?tab=`) → that org's page in the browser. */
export const OrgRouteRedirect = () => {
  const { orgId = "" } = useParams<{ orgId: string }>();
  const { search } = useLocation();
  const reaches = useReachesTenants();
  if (reaches === null) return null;
  if (reaches) return <Navigate replace to={legacyOrgHref(orgId, search)} />;
  return <StandaloneOrg orgId={orgId} search={search} />;
};

/** `/admin/users/:userId` → the Users list with that user open. */
export const UserRouteRedirect = () => {
  const { userId = "" } = useParams<{ userId: string }>();
  const reaches = useReachesTenants();
  if (reaches === null) return null;
  if (reaches) return <Navigate replace to={legacyUserHref(userId)} />;
  return <AdminUserDetail userId={userId} />;
};

/** `/admin/workspaces/:workspaceId` (`?tab=health` from workspace health) → under its org. */
export const WorkspaceRouteRedirect = () => {
  const { workspaceId = "" } = useParams<{ workspaceId: string }>();
  const reaches = useReachesTenants();
  if (reaches === null) return null;
  if (!reaches) return <AdminWorkspaceDetail workspaceId={workspaceId} />;
  return <LegacyWorkspaceRedirect workspaceId={workspaceId} />;
};

/**
 * A workspace link names no org, and the browser needs one, so this asks the server
 * which org the workspace is in and then goes there, carrying its `?tab=`.
 *
 * **A workspace with no org keeps its own page.** There is no tier to put it under, and
 * an orphaned workspace is exactly the one an operator needs to be able to open.
 */
export const LegacyWorkspaceRedirect = ({ workspaceId }: { workspaceId: string }) => {
  const workspace = useAdminWorkspaceDetail(workspaceId);
  const { search } = useLocation();
  const tab = new URLSearchParams(search).get("tab");
  const orgId = workspace.data?.org_id;
  if (orgId) return <Navigate replace to={workspaceHref(orgId, workspaceId, tab)} />;
  if (workspace.data) return <AdminWorkspaceDetail workspaceId={workspaceId} />;
  return (
    <div className='p-6' data-testid='admin-tenants-workspace-redirect'>
      <AdminAsync query={workspace} noun='this workspace' rows={3}>
        {() => null}
      </AdminAsync>
    </div>
  );
};

/** One org's pages on their old route, for staff the browser is out of reach for. */
const StandaloneOrg = ({ orgId, search }: { orgId: string; search: string }) => {
  const navigate = useNavigate();
  const params = new URLSearchParams(search);
  const page = orgPageFrom(params.get("section") ?? params.get("tab"));
  const links: OrgPageLinks = {
    page: (p) => standaloneOrgPageHref(orgId, p),
    member: (userId) => ROUTES.ADMIN.USER_DETAIL(userId),
    workspace: (id) => ROUTES.ADMIN.WORKSPACE_DETAIL(id),
    // A client-side navigation; nothing waits on it.
    selectPage: (p) => {
      void navigate(standaloneOrgPageHref(orgId, p));
    }
  };
  return (
    <div className='mx-auto max-w-7xl' data-testid='admin-org-standalone'>
      <OrgPagesStrip page={page} href={links.page} />
      <AdminOrgDetail orgId={orgId} page={page} item={null} links={links} />
    </div>
  );
};
