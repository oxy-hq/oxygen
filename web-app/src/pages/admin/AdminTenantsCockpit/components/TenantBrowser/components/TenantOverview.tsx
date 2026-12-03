import { BuildingsIcon, HandshakeIcon, UserIcon } from "@phosphor-icons/react";
import TablePagination from "@/components/ui/TablePagination";
import { AdminEmptyState } from "@/pages/admin/components/AdminEmptyState";
import { AdminKpiStrip } from "@/pages/admin/components/AdminKpiStrip";
import { AdminLinkedList, AdminLinkedRow } from "@/pages/admin/components/AdminLinkedRow";
import { AdminSectionLabel } from "@/pages/admin/components/AdminSectionLabel";
import { AdminToneTag } from "@/pages/admin/components/AdminToneTag";
import { platformRoleKind, RoleBadge } from "@/pages/admin/components/RoleBadge";
import type { AdminOrgMeta, AdminUserRow } from "@/services/api/adminTenants";
import type { AdminPartnerSummary } from "@/types/adminPartners";
import { countOf, formatCount } from "../../../../utils";
import {
  type OrgFleetSummary,
  type TenantSelection,
  tenantHref,
  USERS_PAGE_SIZE,
  usersPageLabel
} from "../../../tenantBrowserModel";

/**
 * The pane with nothing selected: "what is out there?" before "which one thing?".
 *
 * It lists what the column lists, with the detail a column has no room for (slug,
 * partner, workspaces, email). On a wide screen that is a second view of the column; on
 * a narrow one, where the tiers do not render, it is the way in.
 */
export const OrgsOverview = ({
  rows,
  matching,
  summary,
  selection
}: {
  /** The pages loaded so far, not necessarily every match. */
  rows: readonly AdminOrgMeta[];
  /** How many match on the server, when it has said. */
  matching: number | undefined;
  /** The directory's counts, or `null` while the server has not answered. */
  summary: OrgFleetSummary | null;
  selection: TenantSelection;
}) => (
  <div className='space-y-6' data-testid='admin-tenants-overview-orgs'>
    {summary && <OrgsKpis summary={summary} />}
    <section className='space-y-3'>
      <AdminSectionLabel
        trailing={
          <span className='tabular-nums' data-testid='admin-tenants-overview-orgs-count'>
            {matching !== undefined && matching > rows.length
              ? `${formatCount(rows.length)} of ${formatCount(matching)} shown`
              : `${formatCount(rows.length)} shown`}
          </span>
        }
      >
        Organizations
      </AdminSectionLabel>
      {rows.length === 0 ? (
        <AdminEmptyState size='inline' icon={BuildingsIcon} title='No organization matches.' />
      ) : (
        <OrgsOverviewList rows={rows} selection={selection} />
      )}
    </section>
  </div>
);

const OrgsKpis = ({ summary }: { summary: OrgFleetSummary }) => (
  <AdminKpiStrip
    data-testid='admin-tenants-overview-kpis'
    items={[
      { id: "orgs", label: "Organizations", value: formatCount(summary.total) },
      {
        id: "managed",
        label: "Partner-managed",
        value: formatCount(summary.managed),
        quiet: summary.managed === 0,
        to: tenantHref({ type: "orgs", filter: "managed" })
      },
      {
        id: "empty",
        label: "Empty",
        value: formatCount(summary.empty),
        caption: "no members",
        quiet: summary.empty === 0,
        to: tenantHref({ type: "orgs", filter: "empty" })
      },
      {
        id: "partners",
        label: "Partners",
        value: formatCount(summary.partners),
        quiet: summary.partners === 0,
        to: tenantHref({ type: "partners" })
      }
    ]}
  />
);

/** The loaded orgs, with the detail a column has no room for. */
const OrgsOverviewList = ({
  rows,
  selection
}: {
  rows: readonly AdminOrgMeta[];
  selection: TenantSelection;
}) => (
  <AdminLinkedList>
    {rows.map((o) => (
      <AdminLinkedRow
        key={o.id}
        to={tenantHref({
          type: "orgs",
          id: o.id,
          query: selection.query,
          filter: selection.filter,
          partner: selection.partner
        })}
        icon={BuildingsIcon}
        primary={o.name}
        secondary={o.partner ? `/${o.slug} · managed by ${o.partner.name}` : `/${o.slug}`}
        meta={
          <span className='text-muted-foreground text-xs tabular-nums'>
            {countOf(o.member_count, "member")} · {countOf(o.workspace_count, "workspace")}
          </span>
        }
      />
    ))}
  </AdminLinkedList>
);

export const PartnersOverview = ({
  rows,
  selection
}: {
  rows: readonly AdminPartnerSummary[];
  selection: TenantSelection;
}) => (
  <section className='space-y-3' data-testid='admin-tenants-overview-partners'>
    <AdminSectionLabel trailing={<span className='tabular-nums'>{rows.length} shown</span>}>
      Partners
    </AdminSectionLabel>
    {rows.length === 0 ? (
      // The column beside this pane already says which; saying "No partner matches." with
      // no filter typed sat under the column's "No partners yet." and contradicted it.
      <AdminEmptyState
        size='inline'
        icon={HandshakeIcon}
        title={selection.query ? "No partner matches." : "No partners yet."}
      />
    ) : (
      <AdminLinkedList>
        {rows.map((p) => (
          <AdminLinkedRow
            key={p.org_id}
            to={tenantHref({ type: "partners", id: p.org_id, query: selection.query })}
            icon={HandshakeIcon}
            primary={p.name}
            secondary={`/${p.slug} · since ${new Date(p.created_at).toLocaleDateString()}`}
            meta={
              p.status !== "active" ? (
                <AdminToneTag problem={{ label: p.status, tone: "danger" }} />
              ) : (
                <span className='text-muted-foreground text-xs tabular-nums'>
                  {countOf(p.managed_count, "client")}
                </span>
              )
            }
          />
        ))}
      </AdminLinkedList>
    )}
  </section>
);

export const UsersOverview = ({
  rows,
  total,
  hasMore,
  page,
  onPage,
  selection
}: {
  rows: readonly AdminUserRow[];
  total: number | null;
  hasMore: boolean;
  page: number;
  onPage: (page: number) => void;
  selection: TenantSelection;
}) => (
  <section className='space-y-3' data-testid='admin-tenants-overview-users'>
    <AdminSectionLabel
      trailing={
        <span className='tabular-nums' data-testid='admin-tenants-users-range'>
          {usersPageLabel(page, rows.length, total, hasMore)}
        </span>
      }
    >
      {selection.filter === "no-org" ? "Active users in no org" : "Users"}
    </AdminSectionLabel>
    {rows.length === 0 ? (
      <AdminEmptyState size='inline' icon={UserIcon} title='No user matches.' />
    ) : (
      <AdminLinkedList>
        {rows.map((u) => {
          const kind = platformRoleKind(u.platform_role);
          return (
            <AdminLinkedRow
              key={u.id}
              to={tenantHref({
                type: "users",
                id: u.id,
                query: selection.query,
                filter: selection.filter
              })}
              icon={UserIcon}
              primary={u.name || u.email}
              secondary={u.email}
              meta={
                kind ? (
                  <RoleBadge kind={kind} />
                ) : (
                  <span className='text-muted-foreground text-xs tabular-nums'>
                    {u.org_count} org{u.org_count === 1 ? "" : "s"}
                  </span>
                )
              }
            />
          );
        })}
      </AdminLinkedList>
    )}
    <TablePagination
      currentPage={page}
      totalPages={
        total !== null ? Math.max(1, Math.ceil(total / USERS_PAGE_SIZE)) : page + (hasMore ? 1 : 0)
      }
      totalItems={total ?? page * USERS_PAGE_SIZE + (hasMore ? 1 : 0)}
      pageSize={USERS_PAGE_SIZE}
      onPageChange={onPage}
      itemLabel='users'
    />
  </section>
);
