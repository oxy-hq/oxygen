import type { AppVia, UserWorkspaceAccess } from "@/types/accessControl";

/** How a person comes to open an app, in the console's words. */
export const VIA_LABELS: Record<AppVia, string> = {
  officer: "Officer",
  direct: "Direct",
  team: "Team",
  open: "Everyone in the org"
};

/** `officer, team`: the reasons, or a dash when an older server names none. */
export const viaText = (via: AppVia[] | undefined): string =>
  via && via.length > 0 ? via.map((v) => VIA_LABELS[v] ?? v).join(", ") : "—";

/** Whether a workspace role is the org role flowing down or an override on it. */
export const workspaceSourceText = (source: UserWorkspaceAccess["source"] | undefined): string =>
  source === "override" ? "override" : source === "org" ? "from org role" : "—";
