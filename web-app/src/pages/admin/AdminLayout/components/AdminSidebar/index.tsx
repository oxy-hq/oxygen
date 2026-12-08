import { useLocation, useNavigate } from "react-router-dom";
import OxyLogo from "@/components/OxyLogo";
import type { RailItem } from "@/components/Shell/RailItem";
import { ShellNavSheet } from "@/components/Shell/ShellNavSheet";
import { ToggleRail } from "@/components/Shell/ToggleRail";
import { iconControl } from "@/components/ui/reference/tokens";
import { usePrefetchAdminRoute } from "@/hooks/api/customApps/usePrefetchAdminRoute";
import useCurrentUser from "@/hooks/api/users/useCurrentUser";
import { useWorkspaceHealth } from "@/hooks/api/workspaceHealth/useWorkspaceHealth";
import { cn } from "@/libs/shadcn/utils";
import ROUTES from "@/libs/utils/routes";
import { ADMIN_TONE } from "../../../components/adminTone";
import { isUnhealthyNow, needsAttention } from "../../../components/workspaceHealthTone";
import { ADMIN_NAV, ADMIN_NAV_GROUPS, itemReachable, navItemReachable } from "../../adminNav";
import { Footer } from "./components/Footer";

/**
 * Whether a rail entry is the page you are on.
 *
 * Tenant entries carry a `?type=` query and share one pathname, so they match on the
 * active type; everything else matches by path prefix, and the longest match wins.
 */
function isItemActive(to: string, pathname: string, tenantType: string): boolean {
  const [itemPath, itemQuery] = to.split("?");
  const itemType = itemQuery ? new URLSearchParams(itemQuery).get("type") : null;
  if (itemType) return pathname === ROUTES.ADMIN.TENANTS && tenantType === itemType;
  if (!pathname.startsWith(itemPath)) return false;
  // A page under another entry's path (`/admin/airhouse/stats`) is its own entry,
  // not its parent's as well.
  return !ADMIN_NAV.some((other) => {
    const otherPath = other.to.split("?")[0];
    return otherPath.length > itemPath.length && pathname.startsWith(otherPath);
  });
}

const GROUP_KEYS = Object.keys(ADMIN_NAV_GROUPS) as (keyof typeof ADMIN_NAV_GROUPS)[];

/** The Workspace-health count's colours, in the console's one status vocabulary: danger
 *  once a workspace is unhealthy rather than merely degraded, warn before that. */
function attentionTone(hasUnhealthy: boolean): { tag: string; dot: string } {
  const tone = ADMIN_TONE[hasUnhealthy ? "danger" : "warn"];
  return { tag: cn(tone.bg, tone.text), dot: tone.dot };
}

/**
 * The console's entries as the product rail draws them (`ToggleRail`): one group per
 * `ADMIN_NAV_GROUPS` heading, only the entries this person's standing reaches, and on
 * Workspace health how many workspaces want a person.
 */
function useAdminRail(): { groups: RailItem[][]; groupTitles: string[] } {
  const location = useLocation();
  const navigate = useNavigate();
  // The directory's active entity type, so the tenant nav shortcuts light up in
  // lockstep with the directory's own header switcher (both read `?type=`).
  const currentTenantType = new URLSearchParams(location.search).get("type") ?? "orgs";
  const { data: user } = useCurrentUser();
  const isOwner = user?.is_owner ?? false;
  const capabilities = user?.platform_capabilities ?? [];

  // Surface a count of workspaces needing attention right on the nav item,
  // so operators see trouble without opening the Workspace health page.
  // Same 30s-stale rollup the health page reads — worst-first, cross-tenant.
  // Only for someone the item is shown to: the endpoint is `operate_platform`,
  // and an App Operator fetching it got a 403 toast on every admin page.
  const { data: health } = useWorkspaceHealth({
    enabled: navItemReachable(ROUTES.ADMIN.WORKSPACE_HEALTH, { isOwner, capabilities })
  });
  // The page's own rule (`needsAttention`): a stale verdict counts, and only a current
  // "unhealthy" turns the badge red — one frozen since August is not today's outage.
  const now = Date.now();
  const attentionCount = health?.workspaces.filter((ws) => needsAttention(ws, now)).length ?? 0;
  const hasUnhealthy = health?.workspaces.some((ws) => isUnhealthyNow(ws, now)) ?? false;

  // One rule per item, in the same order the server applies them: owner-only rooms are
  // a boolean the capability model deliberately cannot reach (the grant table
  // itself); everything else asks for a capability. An item with neither is
  // open to any staff member who got through the console door.
  // Per item, deliberately — `canReachAdminRoute` answers a different question (see its
  // doc): on `/admin/tenants` any one of three capabilities admits you to the page, but
  // each rail link still shows only to whoever holds its own.
  const prefetchFor = usePrefetchAdminRoute();
  const visibleItems = ADMIN_NAV.filter((item) => itemReachable(item, { isOwner, capabilities }));

  const toRailItem = (item: (typeof ADMIN_NAV)[number]): RailItem => {
    const Icon = item.icon;
    const isHealth = item.to === ROUTES.ADMIN.WORKSPACE_HEALTH;
    return {
      key: item.to,
      label: item.label,
      testId: `admin-rail-${item.to.replace(/^\/admin\/?/, "").replace(/[/?=]/g, "-") || "home"}`,
      icon: <Icon className={iconControl} />,
      active: isItemActive(item.to, location.pathname, currentTenantType),
      // A real link, so an entry still opens in a new tab; a plain click stays in the SPA.
      href: item.to,
      onSelect: () => {
        void navigate(item.to);
      },
      // Hovering or focusing an entry starts its page loading (code and first read),
      // so the click lands on a page already on its way.
      onIntent: prefetchFor(item.to),
      attention: isHealth
        ? {
            count: attentionCount,
            tone: attentionTone(hasUnhealthy),
            label: `${attentionCount} ${attentionCount === 1 ? "workspace needs" : "workspaces need"} attention`,
            testId: "workspace-health-nav-badge"
          }
        : undefined
    };
  };

  const shown = GROUP_KEYS.map((group) => ({
    title: ADMIN_NAV_GROUPS[group],
    items: visibleItems.filter((i) => i.group === group).map(toRailItem)
  })).filter((g) => g.items.length > 0);
  return { groups: shown.map((g) => g.items), groupTitles: shown.map((g) => g.title) };
}

/** The console's mark at the rail's head: Oxygen's, 20px in the head's 28px cell. */
function AdminMark() {
  return (
    <span className='flex size-7 items-center justify-center [&>img]:size-5'>
      <OxyLogo />
    </span>
  );
}

/**
 * The admin console's rail: the product rail (`components/Shell/ToggleRail`), so the
 * console and the home are drawn as one product. Oxygen's mark and "Admin" at the head
 * (the mark turns into the open / close toggle under the pointer), the console's groups
 * with their titles while open, and the account menu at the foot.
 *
 * Closed it is the 48px strip of marks, each named in a hint; open, 224px with names.
 * Its open state is the console's own (`sidebarPreference`), not the product rail's.
 */
export function AdminSidebar({ open, onToggle }: { open: boolean; onToggle: () => void }) {
  const { groups, groupTitles } = useAdminRail();
  return (
    <ToggleRail
      open={open}
      onToggle={onToggle}
      logo={<AdminMark />}
      name='Admin'
      groups={groups}
      groupTitles={groupTitles}
      scroll='all'
      bottom={<Footer open={open} />}
    />
  );
}

/** The rail's phone form, for the top bar below `md`: the same entries in the drawer. */
export function AdminNavSheet() {
  const { groups, groupTitles } = useAdminRail();
  return (
    <ShellNavSheet
      title='Admin'
      top={<AdminMark />}
      groups={groups}
      groupTitles={groupTitles}
      bottom={<Footer open />}
    />
  );
}
