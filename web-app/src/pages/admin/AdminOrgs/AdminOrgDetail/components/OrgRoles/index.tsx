import { UsersIcon } from "@phosphor-icons/react";
import { useState } from "react";
import { Button } from "@/components/ui/shadcn/button";
import { Input } from "@/components/ui/shadcn/input";
import { useAdminOrgRoles } from "@/hooks/api/adminTenants/useAdminOrgs";
import type { AdminOrgDetail, OrgRoleMap } from "@/services/api/adminTenants";
import { AdminAsync } from "../../../../components/AdminAsync";
import { AdminEmptyState } from "../../../../components/AdminEmptyState";
import { AdminInfo } from "../../../../components/AdminInfo";
import { type AdminKpi, AdminKpiStrip } from "../../../../components/AdminKpiStrip";
import { AdminSectionLabel } from "../../../../components/AdminSectionLabel";
import { countOf, formatCount } from "../../../../utils";
import { RoleLegend } from "./RoleGlyph";
import { RoleMatrix } from "./RoleMatrix";
import { filterPeople, shownOf } from "./roleMapModel";

/** How many rows are drawn before "Show more": a cell per app per row adds up. */
const ROWS_STEP = 100;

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

const kpis = ({ counts, apps }: OrgRoleMap): AdminKpi[] => {
  const restricted = apps.filter((a) => a.visibility === "members").length;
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
    cell("apps", "Apps", counts.apps, restricted > 0 ? `${restricted} restricted` : undefined)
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
  const [query, setQuery] = useState("");
  const [limit, setLimit] = useState(ROWS_STEP);
  const matching = filterPeople(map.people, query);
  const shown = matching.slice(0, limit);

  return (
    <div className='space-y-3'>
      <AdminKpiStrip items={kpis(map)} data-testid='admin-org-roles-kpis' />
      {map.people.length === 0 ? (
        <AdminEmptyState size='inline' icon={UsersIcon} title='No members yet' />
      ) : (
        <>
          <div className='flex flex-wrap items-center justify-between gap-3'>
            <Input
              type='search'
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder='Find a person'
              aria-label='Find a person'
              className='w-56'
              data-testid='admin-org-roles-search'
            />
            <RoleLegend />
          </div>
          <RoleMatrix map={map} people={shown} orgSlug={orgSlug} memberHref={memberHref} />
          <div className='flex flex-wrap items-center gap-3 text-muted-foreground text-xs'>
            <span data-testid='admin-org-roles-count'>
              {query.trim()
                ? `${countOf(matching.length, "match", "matches")} in ${formatCount(map.people.length)}`
                : `${shownOf(map.people.length, map.people_total)} people`}
              {" · "}
              {shownOf(map.apps.length, map.apps_total)} apps
            </span>
            {shown.length < matching.length ? (
              <Button
                variant='outline'
                size='sm'
                onClick={() => setLimit((n) => n + ROWS_STEP)}
                data-testid='admin-org-roles-more'
              >
                Show {Math.min(ROWS_STEP, matching.length - shown.length)} more
              </Button>
            ) : null}
          </div>
        </>
      )}
    </div>
  );
};
