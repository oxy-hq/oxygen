import { UsersIcon } from "@phosphor-icons/react";
import { useMemo } from "react";
import { type RoleMapDoor, RoleMapPanel } from "@/components/roleMap";
import { useAdminOrgRoles } from "@/hooks/api/adminTenants/useAdminOrgs";
import ROUTES from "@/libs/utils/routes";
import type { AdminOrgDetail } from "@/services/api/adminTenants";
import type { OrgRoleMap } from "@/types/accessControl";
import { AdminAsync } from "../../../../components/AdminAsync";
import { AdminEmptyState } from "../../../../components/AdminEmptyState";
import { AdminInfo } from "../../../../components/AdminInfo";
import { type AdminKpi, AdminKpiStrip } from "../../../../components/AdminKpiStrip";
import { AdminSectionLabel } from "../../../../components/AdminSectionLabel";
import { orgRoleKind, RoleBadge } from "../../../../components/RoleBadge";
import { formatCount } from "../../../../utils";

/**
 * The org's Roles page: how many hold each role, then who holds what, app by app.
 *
 * It reads; it changes nothing. A person's name opens their page (where one decision
 * can be explained), and an app's name opens its console (where its access is edited).
 */
export const OrgRolesPage = ({
  detail,
  memberHref
}: {
  detail: AdminOrgDetail;
  memberHref: (userId: string) => string;
}) => {
  const roles = useAdminOrgRoles(detail.id);
  return (
    <section className='space-y-3' data-testid='admin-org-page-roles'>
      <AdminSectionLabel
        trailing={
          <AdminInfo side='left' data-testid='admin-org-roles-info'>
            Every role this org hands out: the org role, what it gives on the workspace, and the
            role on each app, for each member and for crew who hold an app grant. Oxy staff,
            partners and service accounts are not listed.
          </AdminInfo>
        }
      >
        Roles
      </AdminSectionLabel>
      <AdminAsync query={roles} noun='roles' rows={6}>
        {(map) => <RolesBody map={map} orgSlug={detail.slug} memberHref={memberHref} />}
      </AdminAsync>
    </section>
  );
};

const kpis = ({ counts }: OrgRoleMap): AdminKpi[] => {
  const restricted = counts.restricted_apps;
  const cell = (id: string, label: string, n: number, caption?: string): AdminKpi => ({
    id,
    label,
    value: formatCount(n),
    quiet: n === 0,
    caption
  });
  return [
    cell("owners", "Owners", counts.owners),
    cell("admins", "Admins", counts.admins),
    cell("members", "Members", counts.members),
    cell("crew", "Crew", counts.crew, "active"),
    cell("teams", "Teams", counts.teams),
    cell(
      "apps",
      "Apps",
      counts.apps,
      restricted > 0 ? `${formatCount(restricted)} restricted` : undefined
    )
  ];
};

const RolesBody = ({
  map,
  orgSlug,
  memberHref
}: {
  map: OrgRoleMap;
  orgSlug: string;
  memberHref: (userId: string) => string;
}) => {
  // One object for the life of the page: the grid's rows are drawn again when it changes.
  const door = useMemo<RoleMapDoor>(
    () => ({
      testId: "admin-org-roles",
      personHref: memberHref,
      appHref: (app) => `${ROUTES.ADMIN.CUSTOMER_APPS}/${orgSlug}/${app.slug}`,
      orgRole: (role) => <RoleBadge kind={orgRoleKind(role)} />
    }),
    [memberHref, orgSlug]
  );
  return (
    <div className='space-y-3'>
      <AdminKpiStrip items={kpis(map)} data-testid='admin-org-roles-kpis' />
      {map.people.length === 0 ? (
        <AdminEmptyState size='inline' icon={UsersIcon} title='No members yet' />
      ) : (
        <RoleMapPanel map={map} door={door} />
      )}
    </div>
  );
};
