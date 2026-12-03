import { HandshakeIcon } from "@phosphor-icons/react";
import { cn } from "@/libs/shadcn/utils";
import { AdminToneTag } from "@/pages/admin/components/AdminToneTag";
import { ColumnPane, type SelectHow } from "@/pages/admin/components/ColumnBrowser";
import { platformRoleKind, RoleBadge } from "@/pages/admin/components/RoleBadge";
import type { AdminOrgMeta, AdminUserRow } from "@/services/api/adminTenants";
import type { AdminPartnerSummary } from "@/types/adminPartners";
import { type TenantSelection, tenantHref } from "../../../tenantBrowserModel";

/** What every first-tier column takes: the rows, the selection, and the keys. */
interface EntityColumnProps<T> {
  rows: readonly T[];
  selection: TenantSelection;
  onSelect: (id: string, how: SelectHow) => void;
  onLeaveColumn: (delta: -1 | 1) => void;
}

export const TENANTS_TESTID = "admin-tenants-browser";

/** The first tier's width. The names it holds are org names, so it grows at `2xl`. */
const FIRST_TIER = "w-56 2xl:w-64";

const keep = (s: TenantSelection) => ({ query: s.query, filter: s.filter, partner: s.partner });

/**
 * The Organizations tier: every customer org, alphabetical.
 *
 * **One trailing signal per row**, the custom-app browser's rule: how many members, faded
 * at zero so an empty tenant reads as one at a glance. A partner-managed org carries a
 * handshake before it — who manages it is the relationship this surface is about — and
 * names the partner on hover; the partner's own row is under Partners.
 */
export const OrgsColumn = ({
  rows,
  total,
  onReachEnd,
  loadingMore,
  selection,
  onSelect,
  onLeaveColumn
}: EntityColumnProps<AdminOrgMeta> & {
  /** How many orgs match on the server; the column holds the pages loaded so far. */
  total?: number;
  onReachEnd?: () => void;
  loadingMore?: boolean;
}) => (
  <ColumnPane
    id='orgs'
    label='Organizations'
    depth={0}
    width={FIRST_TIER}
    // Names truncate with a title, so this tier gives up width before the rail scrolls.
    minWidth='min-w-32'
    total={total}
    onReachEnd={onReachEnd}
    loadingMore={loadingMore}
    testIdPrefix={TENANTS_TESTID}
    selectedId={selection.id}
    empty={
      selection.query || selection.filter || selection.partner
        ? "No organization matches."
        : "No organizations yet."
    }
    onSelect={onSelect}
    onLeaveColumn={onLeaveColumn}
    rows={rows.map((org) => ({
      id: org.id,
      label: org.name,
      href: tenantHref({ type: "orgs", id: org.id, page: selection.page, ...keep(selection) }),
      children: (
        <>
          <span className='min-w-0 flex-1 truncate' title={`${org.name} · /${org.slug}`}>
            {org.name}
          </span>
          {org.partner && (
            <span
              className='shrink-0 text-subtle-foreground'
              title={`Managed by ${org.partner.name}`}
            >
              <HandshakeIcon className='size-3' aria-label={`managed by ${org.partner.name}`} />
            </span>
          )}
          <span
            className='w-5 shrink-0 text-right text-subtle-foreground tabular-nums'
            title={`${org.member_count} member${org.member_count === 1 ? "" : "s"}`}
          >
            {org.member_count}
          </span>
        </>
      )
    }))}
  />
);

/**
 * The Partners tier. A suspended partner says so, toned; an active one says how many
 * clients it manages, quietly.
 */
export const PartnersColumn = ({
  rows,
  selection,
  onSelect,
  onLeaveColumn
}: EntityColumnProps<AdminPartnerSummary>) => (
  <ColumnPane
    id='partners'
    label='Partners'
    depth={0}
    width={FIRST_TIER}
    testIdPrefix={TENANTS_TESTID}
    selectedId={selection.id}
    empty={selection.query ? "No partner matches." : "No partners yet."}
    onSelect={onSelect}
    onLeaveColumn={onLeaveColumn}
    rows={rows.map((p) => ({
      id: p.org_id,
      label: p.name,
      href: tenantHref({ type: "partners", id: p.org_id, query: selection.query }),
      children: (
        <>
          <span className='min-w-0 flex-1 truncate' title={`${p.name} · /${p.slug}`}>
            {p.name}
          </span>
          {p.status !== "active" ? (
            <AdminToneTag problem={{ label: p.status, tone: "danger" }} />
          ) : (
            <span
              className='shrink-0 tabular-nums text-subtle-foreground'
              title={`${p.managed_count} client${p.managed_count === 1 ? "" : "s"}`}
            >
              {p.managed_count}
            </span>
          )}
        </>
      )
    }))}
  />
);

/**
 * The Users tier. The row ends in the platform role when there is one — `RoleBadge`, the
 * console's one sanctioned identity colour — and otherwise in how many orgs the person
 * belongs to.
 */
export const UsersColumn = ({
  rows,
  selection,
  onSelect,
  onLeaveColumn
}: EntityColumnProps<AdminUserRow>) => (
  <ColumnPane
    id='users'
    label='Users'
    depth={0}
    width={FIRST_TIER}
    testIdPrefix={TENANTS_TESTID}
    selectedId={selection.id}
    empty={selection.query || selection.filter ? "No user matches." : "No users yet."}
    onSelect={onSelect}
    onLeaveColumn={onLeaveColumn}
    rows={rows.map((u) => ({
      id: u.id,
      label: u.name || u.email,
      href: tenantHref({ type: "users", id: u.id, ...keep(selection) }),
      children: <UserRowBody user={u} />
    }))}
  />
);

const UserRowBody = ({ user }: { user: AdminUserRow }) => {
  const kind = platformRoleKind(user.platform_role);
  return (
    <>
      <span
        className={cn("min-w-0 flex-1 truncate", user.status === "deleted" && "line-through")}
        title={user.email}
      >
        {user.name || user.email}
        {/* Two people share a name more often than an address: the address tells them apart. */}
        {user.name && user.name !== user.email ? (
          <span className='ml-1.5 text-subtle-foreground' data-testid='admin-tenants-user-email'>
            {user.email}
          </span>
        ) : null}
      </span>
      {kind ? (
        <RoleBadge kind={kind} />
      ) : (
        <span
          className='shrink-0 tabular-nums text-subtle-foreground'
          title={`${user.org_count} org${user.org_count === 1 ? "" : "s"}`}
        >
          {user.org_count}
        </span>
      )}
    </>
  );
};
