import { TenantBrowser } from "./components/TenantBrowser";
import { TenantBrowserHeader } from "./components/TenantBrowserHeader";
import TenantMap from "./components/TenantMap";
import { LegacyWorkspaceRedirect } from "./redirects";
import { useTenantSelection } from "./useTenantSelection";

/**
 * Tenant management — organizations, partners and users — as one column browser
 * (`components/TenantBrowser`), the shape `/admin/apps` has: an org, then its pages,
 * then the member or workspace, then whatever is selected.
 *
 * **The frame is the browser's, not `AdminPage`'s.** A browser owns the viewport: its
 * tiers scroll on their own and the path bar sits on the bottom edge, which a padded,
 * page-scrolling frame cannot hold. The heading is the top bar's breadcrumb.
 *
 * **The relationship map stays a view, not a tier.** It answers "who manages whom"
 * across every partner at once — a tree three levels deep, open in many places — and a
 * column browser shows exactly one path through a tree. Its nodes open the browser.
 */
export default function AdminTenantsCockpit() {
  const selection = useTenantSelection();

  // An old `?type=workspaces&id=` link: find the workspace's org, then land under it.
  if (selection.legacyWorkspace)
    return <LegacyWorkspaceRedirect workspaceId={selection.legacyWorkspace} />;

  return (
    <div
      data-testid='admin-tenants-cockpit'
      className='flex h-[calc(100vh-3.5rem)] min-h-0 flex-col supports-[height:100dvh]:h-[calc(100dvh-3.5rem)]'
    >
      <TenantBrowserHeader selection={selection} />
      {selection.view === "map" ? (
        <div className='min-h-0 flex-1 overflow-auto'>
          <TenantMap onFocus={selection.focus} />
        </div>
      ) : (
        <TenantBrowser selection={selection} />
      )}
    </div>
  );
}
