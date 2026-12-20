import type { AppAudience, AudiencePerson, AudienceVia } from "@/types/accessControl";

/**
 * Pure helpers for the "Who can open this" list: how each person gets in, who they are
 * on screen, and the count line. Every field the server may not send yet is read as absent.
 */

/** One reason a person can open the app, in the dialog's words. */
export const viaLabel = (via: AudienceVia, orgRole: AudiencePerson["org_role"]): string => {
  switch (via.kind) {
    case "officer":
      return orgRole === "owner" ? "Owner" : orgRole === "admin" ? "Admin" : "Officer";
    case "direct":
      return "Direct";
    case "team":
      return via.team_name ? `Team: ${via.team_name}` : "Team";
    case "open":
      return "Everyone in the org";
    default:
      return "—";
  }
};

/** Every way in, joined; "—" when the server names none. */
export const howText = (person: Pick<AudiencePerson, "via" | "org_role">): string => {
  const via = person.via ?? [];
  return via.length > 0 ? via.map((v) => viaLabel(v, person.org_role)).join(", ") : "—";
};

/** The second line of a person: their email, or "Crew" for a PIN-holder who has none. */
export const identityText = (person: Pick<AudiencePerson, "kind" | "email">): string =>
  person.kind === "frontline" ? "Crew" : (person.email ?? "—");

export const roleText = (role: AudiencePerson["app_role"] | undefined): string =>
  role === "admin" ? "Admin" : role === "member" ? "Member" : "—";

const grouped = (n: number) => n.toLocaleString("en-US");
const peopleOf = (n: number) => `${grouped(n)} ${n === 1 ? "person" : "people"}`;

/** "12 people", or "Showing 100 of 4,210 people" when the list was cut. */
export const countText = (
  audience: Pick<AppAudience, "total" | "truncated" | "people">
): string => {
  const shown = (audience.people ?? []).length;
  return audience.truncated && shown < audience.total
    ? `Showing ${grouped(shown)} of ${peopleOf(audience.total)}`
    : peopleOf(audience.total);
};
