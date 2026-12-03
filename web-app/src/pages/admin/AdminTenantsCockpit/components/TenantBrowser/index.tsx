import { type ReactNode, type RefObject, useCallback, useMemo, useState } from "react";
import { Skeleton } from "@/components/ui/shadcn/skeleton";
import { useAdminPartners } from "@/hooks/api/adminPartners";
import {
  useAdminOrgDetail,
  useAdminOrgPages,
  useAdminOrgSummary
} from "@/hooks/api/adminTenants/useAdminOrgs";
import { useAdminUserDetail, useAdminUsersPage } from "@/hooks/api/adminTenants/useAdminUsers";
import AdminUserDetail from "@/pages/admin/AdminUsers/AdminUserDetail";
import { AdminAsync } from "@/pages/admin/components/AdminAsync";
import { PathBar, useRailFocus } from "@/pages/admin/components/ColumnBrowser";
import {
  isItemPage,
  orgColumnQuery,
  orgFleetSummary,
  type TenantPathNames,
  tenantPath,
  usersListQuery
} from "../../tenantBrowserModel";
import { useDebounced } from "../../useDebounced";
import type { TenantSelectionActions } from "../../useTenantSelection";
import PartnerPane from "../panes/PartnerPane";
import {
  OrgsColumn,
  PartnersColumn,
  TENANTS_TESTID,
  UsersColumn
} from "./components/EntityColumns";
import { OrgItemsColumn, OrgPagesColumn } from "./components/OrgColumns";
import { OrgPane } from "./components/OrgPane";
import { OrgsOverview, PartnersOverview, UsersOverview } from "./components/TenantOverview";

/**
 * `/admin/tenants` as a column browser, the shape `/admin/apps` has: organizations, then
 * the selected org's pages, then — under Members and Workspaces — the member or the
 * workspace, then whatever is selected. Partners and Users are one tier and a pane.
 *
 * It replaces a rail beside one 1,376px scrolling org page: getting from Globex's failed
 * compile to Initech's took a click in the rail, a scroll past four sections, and the same
 * again; a workspace opened as a page of its own, the org one link away. Here every tier
 * stays on screen and the keys are the custom-app browser's (`useColumnKeys`): ↑↓ select,
 * → and ← move between tiers, type-ahead finds a name.
 *
 * It reuses that browser's `ColumnPane`, `PathBar` and `useRailFocus` rather than copying
 * them, so the surfaces cannot drift apart in how a column behaves.
 */
export const TenantBrowser = ({ selection }: { selection: TenantSelectionActions }) => {
  if (selection.type === "partners") return <PartnersBrowser selection={selection} />;
  if (selection.type === "users") return <UsersBrowser selection={selection} />;
  return <OrgsBrowser selection={selection} />;
};

/**
 * Rail, pane and path bar. **Below `lg` the tiers do not render**, as on `/admin/apps`:
 * the pane alone, whose overview lists the entities and whose org pages carry a strip of
 * page links, with the path bar as the way back up.
 */
const BrowserFrame = ({
  railRef,
  rail,
  pane,
  path
}: {
  railRef: RefObject<HTMLDivElement | null>;
  rail: ReactNode;
  pane: ReactNode;
  path: ReturnType<typeof tenantPath>;
}) => (
  <div className='flex min-h-0 flex-1 flex-col' data-testid={TENANTS_TESTID}>
    <div className='flex min-h-0 flex-1'>
      {/* The rail yields before the pane does — the custom-app browser's measured rule:
          the rail may shrink and scroll, the deepest tier kept in view by `useRailFocus`. */}
      <div
        ref={railRef}
        className='flex min-h-0 min-w-0 shrink overflow-x-auto max-lg:hidden'
        data-testid={`${TENANTS_TESTID}-rail`}
      >
        {rail}
      </div>
      <div
        className='min-h-0 min-w-0 flex-1 overflow-y-auto lg:min-w-xl'
        data-testid={`${TENANTS_TESTID}-pane`}
      >
        {pane}
      </div>
    </div>
    <div className='flex shrink-0 items-center border-t'>
      <PathBar segments={path} testId={`${TENANTS_TESTID}-path`} />
    </div>
  </div>
);

const OrgsBrowser = ({ selection }: { selection: TenantSelectionActions }) => {
  // Server-side search and paging. The column used to drain every page of the
  // directory before its first paint and narrow it here; now the server narrows, the
  // first hundred paint, and the rest arrive as the column scrolls. Debounced, or every
  // keystroke in the filter box is a request.
  const search = useDebounced(selection.query);
  const narrowing = orgColumnQuery({
    query: search,
    filter: selection.filter,
    partner: selection.partner
  });
  const pages = useAdminOrgPages(narrowing);
  const counts = useAdminOrgSummary(narrowing);
  const listed = useMemo(() => pages.data?.pages.flat() ?? [], [pages.data]);
  // An org opened by link (`/admin/orgs/:id`, the palette, a partner's clients) may be on
  // a page the column has not reached. Its detail names it and puts it at the top of the
  // column, selected — the users column's rule.
  const inList = listed.some((o) => o.id === selection.id);
  const opened = useAdminOrgDetail(inList ? undefined : (selection.id ?? undefined)).data;
  const rows = useMemo(
    () => (opened && !opened.is_partner ? [opened, ...listed] : listed),
    [opened, listed]
  );
  const summary = counts.data ? orgFleetSummary(counts.data) : null;
  const hasOrg = Boolean(selection.id);
  const itemPage = hasOrg && isItemPage(selection.page) ? selection.page : null;
  const depths = useMemo(() => (itemPage ? [0, 1, 2] : hasOrg ? [0, 1] : [0]), [itemPage, hasOrg]);
  const { railRef, moveFocus } = useRailFocus(depths);
  const names = useOrgPathNames(selection, rows);
  const { hasNextPage, isFetchingNextPage, fetchNextPage } = pages;
  const loadMore = useCallback(() => {
    if (hasNextPage && !isFetchingNextPage) fetchNextPage();
  }, [hasNextPage, isFetchingNextPage, fetchNextPage]);

  return (
    <AdminAsync query={pages} noun='organizations' className='p-6' skeleton={<BrowserSkeleton />}>
      {() => (
        <BrowserFrame
          railRef={railRef}
          path={tenantPath(selection, names)}
          rail={
            <>
              <OrgsColumn
                rows={rows}
                total={
                  counts.data ? counts.data.matching + (rows.length - listed.length) : undefined
                }
                onReachEnd={hasNextPage ? loadMore : undefined}
                loadingMore={isFetchingNextPage}
                selection={selection}
                onSelect={selection.selectEntity}
                onLeaveColumn={(delta) => moveFocus(0, delta)}
              />
              {hasOrg && (
                <OrgPagesColumn
                  selection={selection}
                  onSelect={selection.selectPage}
                  onLeaveColumn={(delta) => moveFocus(1, delta)}
                />
              )}
              {itemPage && (
                <OrgItemsColumn
                  page={itemPage}
                  selection={selection}
                  onSelect={selection.selectItem}
                  onLeaveColumn={(delta) => moveFocus(2, delta)}
                />
              )}
            </>
          }
          pane={
            hasOrg ? (
              <OrgPane selection={selection} />
            ) : (
              <div className='p-6'>
                <OrgsOverview
                  rows={listed}
                  matching={counts.data?.matching}
                  summary={summary}
                  selection={selection}
                />
              </div>
            )
          }
        />
      )}
    </AdminAsync>
  );
};

/** The org's name from the list, and the member's or workspace's from the org. */
function useOrgPathNames(
  selection: TenantSelectionActions,
  orgs: readonly { id: string; name: string }[]
): TenantPathNames {
  const { data: detail } = useAdminOrgDetail(selection.item ? (selection.id ?? "") : "");
  const entity = orgs.find((o) => o.id === selection.id)?.name ?? null;
  if (!selection.item || !detail) return { entity };
  const item =
    selection.page === "members"
      ? detail.owners.find((m) => m.user_id === selection.item)
      : detail.workspaces.find((w) => w.id === selection.item);
  const label = item && ("user_id" in item ? item.name || item.email : item.name);
  return { entity, item: label ?? null };
}

const PartnersBrowser = ({ selection }: { selection: TenantSelectionActions }) => {
  const partners = useAdminPartners();
  const { railRef, moveFocus } = useRailFocus(useMemo(() => [0], []));
  const q = selection.query.trim().toLowerCase();
  const rows = (partners.data ?? [])
    .filter((p) => !q || p.name.toLowerCase().includes(q) || p.slug.toLowerCase().includes(q))
    .sort((a, b) => a.name.localeCompare(b.name, undefined, { sensitivity: "base" }));
  const entity = partners.data?.find((p) => p.org_id === selection.id)?.name;

  return (
    <AdminAsync query={partners} noun='partners' className='p-6' skeleton={<BrowserSkeleton />}>
      {() => (
        <BrowserFrame
          railRef={railRef}
          path={tenantPath(selection, { entity })}
          rail={
            <PartnersColumn
              rows={rows}
              selection={selection}
              onSelect={selection.selectEntity}
              onLeaveColumn={(delta) => moveFocus(0, delta)}
            />
          }
          pane={
            selection.id ? (
              <PartnerPane
                partnerId={selection.id}
                onClose={() => selection.selectEntity(null, "pointer")}
              />
            ) : (
              <div className='p-6'>
                <PartnersOverview rows={rows} selection={selection} />
              </div>
            )
          }
        />
      )}
    </AdminAsync>
  );
};

const UsersBrowser = ({ selection }: { selection: TenantSelectionActions }) => {
  // Server-side search and paging: narrowing has to happen before the page is cut.
  // Debounced, or every keystroke in the filter is a request.
  const search = useDebounced(selection.query.trim());
  // A new search or filter starts at page 1, without an effect: the page is kept beside the
  // filters it was chosen under, and read as 1 once they move.
  const pagingKey = `${search}\u0000${selection.filter ?? ""}`;
  const [paging, setPaging] = useState({ key: pagingKey, page: 1 });
  const currentPage = paging.key === pagingKey ? paging.page : 1;
  const users = useAdminUsersPage(
    usersListQuery({ query: search, filter: selection.filter }, currentPage)
  );
  const { railRef, moveFocus } = useRailFocus(useMemo(() => [0], []));
  const page = users.data?.rows ?? [];
  const listed = page.find((u) => u.id === selection.id);
  // A user opened by link (`/admin/users/:id`, the palette, an org's members) may not be
  // on the page of 50 on screen. The pane already fetches them, so the same query
  // (same cache) names them in the path bar and puts their row at the top of the column,
  // selected — rather than a UUID in the path bar and a column with nothing selected.
  const opened = useAdminUserDetail(listed ? undefined : (selection.id ?? undefined)).data;
  const rows = !listed && opened ? [opened, ...page] : page;
  const entity = listed ?? opened;

  return (
    <AdminAsync query={users} noun='users' className='p-6' skeleton={<BrowserSkeleton />}>
      {() => (
        <BrowserFrame
          railRef={railRef}
          path={tenantPath(selection, { entity: entity ? entity.name || entity.email : null })}
          rail={
            <UsersColumn
              rows={rows}
              selection={selection}
              onSelect={selection.selectEntity}
              onLeaveColumn={(delta) => moveFocus(0, delta)}
            />
          }
          pane={
            selection.id ? (
              <AdminUserDetail userId={selection.id} embedded />
            ) : (
              <div className='p-6'>
                <UsersOverview
                  rows={page}
                  total={users.data?.total ?? null}
                  hasMore={users.data?.hasMore ?? false}
                  page={currentPage}
                  onPage={(next) => setPaging({ key: pagingKey, page: next })}
                  selection={selection}
                />
              </div>
            )
          }
        />
      )}
    </AdminAsync>
  );
};

const BrowserSkeleton = () => (
  <div className='flex gap-4 p-6'>
    <Skeleton className='h-64 w-56' />
    <Skeleton className='h-64 flex-1' />
  </div>
);
