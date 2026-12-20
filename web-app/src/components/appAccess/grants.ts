import type {
  AppVisibility,
  GrantablePerson,
  GranteeRef,
  GrantRole,
  Team
} from "@/types/appAccess";
import type { GrantRow } from "./GrantList";

/**
 * Pure helpers for editing an app's access list.
 *
 * Split out of the dialog so the rules that actually matter — a grantee appears at
 * most once, the two kinds never collide, a team's headcount is what the grant
 * really reaches — are testable without mounting React.
 */

/**
 * Identity of a grantee across both kinds. A user and a team CAN share a UUID
 * (different tables), so the kind has to be part of the key.
 */
export const grantKey = (kind: "user" | "team", id: string): string => `${kind}:${id}`;

export const addGrant = (
  grants: GranteeRef[],
  kind: "user" | "team",
  id: string,
  role: GrantRole = "member"
): GranteeRef[] =>
  grants.some((g) => g.kind === kind && g.id === id) ? grants : [...grants, { kind, id, role }];

export const removeGrant = (
  grants: GranteeRef[],
  kind: "user" | "team",
  id: string
): GranteeRef[] => grants.filter((g) => !(g.kind === kind && g.id === id));

export const setGrantRole = (
  grants: GranteeRef[],
  kind: "user" | "team",
  id: string,
  role: GrantRole
): GranteeRef[] => grants.map((g) => (g.kind === kind && g.id === id ? { ...g, role } : g));

export const grantedKeys = (grants: GranteeRef[]): Set<string> =>
  new Set(grants.map((g) => grantKey(g.kind, g.id)));

/**
 * Join grants back to their display data.
 *
 * A grantee whose team or person has since disappeared still renders — as
 * "Unknown", not dropped. Silently hiding a row would mean saving the dialog
 * quietly deleted a grant the admin never saw.
 */
export const toGrantRows = (
  grants: GranteeRef[],
  teams: Team[],
  people: GrantablePerson[]
): GrantRow[] => {
  const teamById = new Map(teams.map((t) => [t.id, t]));
  const personById = new Map(people.map((p) => [p.user_id, p]));

  return grants.map((g) => {
    if (g.kind === "team") {
      const team = teamById.get(g.id);
      return {
        ...g,
        name: team?.name ?? "Unknown team",
        detail: team
          ? `${team.member_count} ${team.member_count === 1 ? "person" : "people"}`
          : null
      };
    }
    const person = personById.get(g.id);
    return {
      ...g,
      name: person?.name ?? "Unknown person",
      detail: person?.email ?? null
    };
  });
};

/**
 * Roughly how many people the current list reaches.
 *
 * Deliberately approximate: someone in two granted teams is counted twice. Now only the
 * fallback, for a door with no audience endpoint (the partner console): where the audience
 * has loaded, the dialog shows its real `total` instead.
 */
export const estimateReach = (grants: GranteeRef[], teams: Team[]): number => {
  const teamById = new Map(teams.map((t) => [t.id, t]));
  return grants.reduce(
    (sum, g) => sum + (g.kind === "team" ? (teamById.get(g.id)?.member_count ?? 0) : 1),
    0
  );
};

/**
 * Whether the form differs from what is saved: the visibility, or the set of grants and
 * their roles. Order does not count, so a list the server sorted differently is not an edit.
 */
export const hasUnsavedChanges = (
  saved: { visibility: AppVisibility; grants: GranteeRef[] } | undefined,
  visibility: AppVisibility,
  grants: GranteeRef[]
): boolean => {
  if (!saved) return false;
  if (saved.visibility !== visibility) return true;
  const key = (g: GranteeRef) => `${g.kind}:${g.id}:${g.role}`;
  const a = new Set(saved.grants.map(key));
  const b = new Set(grants.map(key));
  return a.size !== b.size || [...a].some((k) => !b.has(k));
};

/**
 * The line under the access-list heading. The real saved headcount wins when the
 * audience has loaded, and says it is the saved one while the form has edits; without it
 * (the partner door has no audience) the old estimate stands, marked as one.
 */
export const reachLine = (opts: {
  total: number | undefined;
  estimate: number | null;
  dirty: boolean;
}): string | null => {
  const people = (n: number) => `${n} ${n === 1 ? "person" : "people"}`;
  if (opts.total !== undefined) {
    return opts.dirty
      ? `Saved access reaches ${people(opts.total)}`
      : `Reaches ${people(opts.total)}`;
  }
  return opts.estimate !== null && opts.estimate > 0
    ? `Reaches about ${people(opts.estimate)}`
    : null;
};
