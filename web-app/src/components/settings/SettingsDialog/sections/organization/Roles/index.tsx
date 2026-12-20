import { CircleNotchIcon, UsersIcon } from "@phosphor-icons/react";
import { useMemo, useState } from "react";
import { AppAccessDialog } from "@/components/appAccess";
import { type RoleMapDoor, RoleMapPanel } from "@/components/roleMap";
import { useOrgRoleMap } from "@/hooks/api/appAccess";
import { countOf, formatCount } from "@/libs/utils/count";
import type { OrgRoleMap, OrgRoleMapApp } from "@/types/accessControl";
import type { Organization, OrgRole } from "@/types/organization";

/** "1 owner · 2 admins · 14 members · 3 crew · 2 teams · 5 apps, 1 restricted", zeros left out. */
export function rolesSummary({ counts }: OrgRoleMap): string {
  const restricted = counts.restricted_apps;
  const parts: [number, string][] = [
    [counts.owners, countOf(counts.owners, "owner")],
    [counts.admins, countOf(counts.admins, "admin")],
    [counts.members, countOf(counts.members, "member")],
    [counts.crew, countOf(counts.crew, "crew", "crew")],
    [counts.teams, countOf(counts.teams, "team")],
    [
      counts.apps,
      restricted > 0
        ? `${countOf(counts.apps, "app")}, ${formatCount(restricted)} restricted`
        : countOf(counts.apps, "app")
    ]
  ];
  return parts
    .filter(([n]) => n > 0)
    .map(([, words]) => words)
    .join(" · ");
}

/**
 * Everyone's roles on one page: the org role, the data access it gives, the teams, and
 * the role on each app, with the reason one hover away.
 *
 * Members, Role overrides, Teams and App access each write one part of this; here the
 * parts are read together. Choosing an app's name opens its access, the one thing on
 * the grid an admin changes most.
 */
export default function RolesSection({
  org,
  viewerRole
}: {
  org: Organization;
  viewerRole: OrgRole;
}) {
  const canManage = viewerRole === "owner" || viewerRole === "admin";
  const [editing, setEditing] = useState<OrgRoleMapApp | null>(null);
  const { data: map, isPending, isError } = useOrgRoleMap(org.id, canManage);
  // One object for the life of the page: the grid's rows are drawn again when it changes.
  const door = useMemo<RoleMapDoor>(
    () => ({
      testId: "org-roles",
      onAppChosen: setEditing,
      workspaceHeading: "Data access",
      raisedNote: "Raised by a role override"
    }),
    []
  );

  if (!canManage) {
    return (
      <div className='flex items-center justify-center py-12'>
        <p className='text-muted-foreground text-md'>
          You need to be an organization owner or admin to see everyone's roles.
        </p>
      </div>
    );
  }

  if (isPending) {
    return (
      <div className='flex items-center justify-center py-12'>
        <CircleNotchIcon className='size-5 animate-spin text-muted-foreground' aria-hidden />
        <span className='sr-only'>Loading roles</span>
      </div>
    );
  }

  if (isError || !map) {
    return (
      <p className='py-12 text-center text-muted-foreground text-md'>
        Couldn't load roles. Reopen this page to try again.
      </p>
    );
  }

  if (map.people.length === 0) {
    return (
      <div className='flex flex-col items-center gap-2 rounded-lg border border-dashed px-6 py-12 text-center'>
        <UsersIcon className='size-6 text-muted-foreground' aria-hidden />
        <p className='font-medium text-md'>No members yet</p>
      </div>
    );
  }

  return (
    <div className='flex min-w-0 flex-col gap-4' data-testid='org-roles'>
      <p className='text-muted-foreground text-md' data-testid='org-roles-summary'>
        {rolesSummary(map)}
      </p>
      <RoleMapPanel map={map} door={door} />
      <AppAccessDialog
        open={editing !== null}
        onOpenChange={(open) => !open && setEditing(null)}
        scope={{ kind: "org", orgId: org.id }}
        appId={editing?.id ?? null}
        appName={editing?.name ?? ""}
      />
    </div>
  );
}
