import { viaLabel } from "@/components/appAccess/audience";
import type { OrgRoleMap, OrgRoleMapApp, OrgRoleMapPerson } from "@/services/api/adminTenants";
import type { AudienceVia } from "@/types/accessControl";
import { formatCount } from "../../../../utils";

/**
 * The org role map, read for the page: one person and one app make a cell.
 *
 * The server states reasons (an officer, an org-wide app, a grant) and never a cell, so
 * an org-wide app is not repeated once per member. `reasonsFor` puts them together the
 * way `oxy_tenancy::org_teams::role_map::reasons` does, in the same order; that function's
 * integration test holds the server's own expansion to the audience read.
 */

export type AppRole = "admin" | "member";

export interface RoleCell {
  /** The strongest role any reason gives; null when the person cannot open the app. */
  role: AppRole | null;
  via: AudienceVia[];
  /** True when a grant (direct or through a team) is among the reasons. */
  granted: boolean;
}

const OFFICER: AudienceVia = { kind: "officer", role: "admin" };
const OPEN: AudienceVia = { kind: "open", role: "member" };

/** Why `person` reaches `app`: officer, open, then their grants. Empty means they do not. */
export function reasonsFor(person: OrgRoleMapPerson, app: OrgRoleMapApp): AudienceVia[] {
  const via: AudienceVia[] = [];
  if (person.every_app_role) via.push(OFFICER);
  if (person.kind === "member" && app.member_role) via.push(OPEN);
  const held = person.apps.find((a) => a.app_id === app.id);
  return held ? [...via, ...held.via] : via;
}

export function cellOf(person: OrgRoleMapPerson, app: OrgRoleMapApp): RoleCell {
  const via = reasonsFor(person, app);
  const role = via.length === 0 ? null : via.some((v) => v.role === "admin") ? "admin" : "member";
  return {
    role,
    via,
    granted: via.some((v) => v.kind === "direct" || v.kind === "team")
  };
}

const ROLE_WORD: Record<AppRole, string> = { admin: "Admin", member: "Member" };

/** "Admin" / "Member" / "No access". */
export const roleWord = (role: AppRole | null): string => (role ? ROLE_WORD[role] : "No access");

/** Each reason in words, with the role it gives when the reasons disagree. */
export function reasonLines(cell: RoleCell, orgRole: OrgRoleMapPerson["org_role"]): string[] {
  const mixed = new Set(cell.via.map((v) => v.role)).size > 1;
  return cell.via.map((v) => {
    const label = viaLabel(v, orgRole);
    return mixed ? `${label} (${ROLE_WORD[v.role].toLowerCase()})` : label;
  });
}

/** One sentence for a cell, for assistive tech and tests. */
export function cellSummary(
  person: OrgRoleMapPerson,
  app: OrgRoleMapApp,
  cell: RoleCell = cellOf(person, app)
): string {
  const head = `${person.name}, ${app.name}: ${roleWord(cell.role)}`;
  const lines = reasonLines(cell, person.org_role);
  return lines.length > 0 ? `${head}. ${lines.join(", ")}` : head;
}

const WORKSPACE_WORD: Record<string, string> = {
  owner: "Owner",
  admin: "Admin",
  member: "Member",
  viewer: "Viewer"
};

/** The person's role on the org's workspace: the strongest one when there are several. */
export function workspaceRole(person: OrgRoleMapPerson): { label: string; raised: boolean } | null {
  const rank = ["viewer", "member", "admin", "owner"];
  const best = [...person.workspaces].sort(
    (a, b) => rank.indexOf(b.role) - rank.indexOf(a.role)
  )[0];
  if (!best) return null;
  return { label: WORKSPACE_WORD[best.role] ?? best.role, raised: best.source === "override" };
}

/** The names of the teams a person is on, in the map's own order. */
export function teamNames(person: OrgRoleMapPerson, teams: OrgRoleMap["teams"]): string[] {
  return teams.filter((t) => person.teams.includes(t.id)).map((t) => t.name);
}

/** People whose name or address contains `query`, in the map's order. */
export function filterPeople(people: OrgRoleMapPerson[], query: string): OrgRoleMapPerson[] {
  const q = query.trim().toLowerCase();
  if (!q) return people;
  return people.filter(
    (p) => p.name.toLowerCase().includes(q) || (p.email ?? "").toLowerCase().includes(q)
  );
}

/** "12" when everything is shown, "500 of 1,204" when the server cut the list. */
export function shownOf(shown: number, total: number): string {
  return shown < total ? `${formatCount(shown)} of ${formatCount(total)}` : formatCount(total);
}
