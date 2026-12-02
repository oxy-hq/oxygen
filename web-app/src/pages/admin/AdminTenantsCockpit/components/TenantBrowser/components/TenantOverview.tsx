import { BuildingsIcon, HandshakeIcon, UserIcon } from "@phosphor-icons/react";
import { AdminEmptyState } from "@/pages/admin/components/AdminEmptyState";
import { AdminKpiStrip } from "@/pages/admin/components/AdminKpiStrip";
import { AdminLinkedList, AdminLinkedRow } from "@/pages/admin/components/AdminLinkedRow";
import { AdminSectionLabel } from "@/pages/admin/components/AdminSectionLabel";
import { AdminToneTag } from "@/pages/admin/components/AdminToneTag";
import { platformRoleKind, RoleBadge } from "@/pages/admin/components/RoleBadge";
import type { AdminOrgMeta, AdminUserRow } from "@/services/api/adminTenants";
import type { AdminPartnerSummary } from "@/types/adminPartners";
import {
  type OrgFleetSummary,
  type TenantSelection,
  tenantHref
} from "../../../tenantBrowserModel";

const plural = (n: number, word: string) => `${n} ${word}${n === 1 ? "" : "s"}`;

/** The server's default page of users; a full page means there are probably more. */
const USERS_PAGE = 50;

/**
 * The pane with nothing selected: "what is out there?" before "which one thing?".
 *
 * It lists what the column lists, with the detail a column has no room for (slug,
 * partner, workspaces, email). On a wide screen that is a second view of the column; on
 * a narrow one, where the tiers do not render, it is the way in.
 */
export const OrgsOverview = ({
  rows,
  summary,
  selection
}: {
  rows: readonly AdminOrgMeta[];
  summary: OrgFleetSummary;
  selection: TenantSelection;
}) => (
  <div className='space-y-6' data-testid='admin-tenants-overview-orgs'>
    <AdminKpiStrip
      data-testid='admin-tenants-overview-kpis'
      items={[
        { id: "orgs", label: "Organizations", value: summary.total.toLocaleString() },
        {
          id: "managed",
          label: "Partner-managed",
          value: summary.managed.toLocaleString(),
          quiet: summary.managed === 0,
          to: tenantHref({ type: "orgs", filter: "managed" })
        },
        {
          id: "empty",
          label: "Empty",
          value: summary.empty.toLocaleString(),
          caption: "no members",
          quiet: summary.empty === 0,
          to: tenantHref({ type: "orgs", filter: "empty" })
        },
        {
          id: "partners",
          label: "Partners",
          value: summary.partners.toLocaleString(),
          quiet: summary.partners === 0,
          to: tenantHref({ type: "partners" })
        }
      ]}
    />
    <section className='space-y-3'>
      <AdminSectionLabel trailing={<span className='tabular-nums'>{rows.length} shown</span>}>
        Organizations
      </AdminSectionLabel>
      {rows.length === 0 ? (
        <AdminEmptyState size='inline' icon={BuildingsIcon} title='No organization matches.' />
      ) : (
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
                  {plural(o.member_count, "member")} · {plural(o.workspace_count, "workspace")}
                </span>
              }
            />
          ))}
        </AdminLinkedList>
      )}
    </section>
  </div>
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
      <AdminEmptyState size='inline' icon={HandshakeIcon} title='No partner matches.' />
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
                  {p.managed_count} client{p.managed_count === 1 ? "" : "s"}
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
  selection
}: {
  rows: readonly AdminUserRow[];
  selection: TenantSelection;
}) => (
  <section className='space-y-3' data-testid='admin-tenants-overview-users'>
    <AdminSectionLabel
      trailing={
        <span className='tabular-nums'>
          {rows.length >= USERS_PAGE
            ? `first ${rows.length} · filter to search all`
            : `${rows.length} shown`}
        </span>
      }
    >
      Users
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
  </section>
);
