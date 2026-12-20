import type {
  CatalogAction,
  ExplainEnvironment,
  ExplainFact,
  ExplainRequest,
  ExplainResult,
  ExplainTargetKind,
  UserAccess
} from "@/types/accessControl";

/**
 * The "Can this person…" card's request and response, as pure functions: which target an
 * action needs, the body to send, and the result as the sections the card draws.
 */

/** What an action is about; `other` is shown but cannot be explained from here. */
export const targetKindOf = (
  actions: CatalogAction[] | undefined,
  actionId: string
): CatalogAction["target"] | null => actions?.find((a) => a.id === actionId)?.target ?? null;

export const isExplainable = (target: CatalogAction["target"]): target is ExplainTargetKind =>
  target !== "other";

export interface TargetOption {
  value: string;
  label: string;
}

/**
 * The ids the person's own access offers for a target kind: their orgs, or the
 * workspaces and apps inside them. Any id can still be pasted; this is only the short list.
 */
export const targetOptions = (
  kind: ExplainTargetKind | null,
  access: UserAccess | undefined
): TargetOption[] => {
  const orgs = access?.orgs ?? [];
  if (kind === "org") return orgs.map((o) => ({ value: o.org_id, label: o.org_name }));
  if (kind === "workspace") {
    return orgs.flatMap((o) =>
      (o.workspaces ?? []).map((w) => ({ value: w.id, label: `${o.org_name} · ${w.name}` }))
    );
  }
  if (kind === "app") {
    return orgs.flatMap((o) =>
      (o.apps ?? []).map((a) => ({ value: a.app_id, label: `${o.org_name} · ${a.name}` }))
    );
  }
  return [];
};

/** The first of the person's orgs, so an org action opens ready to ask. */
export const defaultTargetId = (
  kind: ExplainTargetKind | null,
  access: UserAccess | undefined
): string => (kind === "org" ? (targetOptions("org", access)[0]?.value ?? "") : "");

export type ExplainInput = {
  userId: string;
  action: string;
  kind: ExplainTargetKind;
  targetId: string;
  environment: ExplainEnvironment;
};

/** The body to POST. A platform action names no target id; an app action names its environment. */
export const buildExplainRequest = (input: ExplainInput): ExplainRequest => ({
  user_id: input.userId,
  action: input.action,
  target: { kind: input.kind, id: input.kind === "platform" ? null : input.targetId.trim() },
  environment: input.kind === "app" ? input.environment : null
});

/** Why the question cannot be asked yet, or null. */
export const explainBlocker = (
  actionId: string,
  kind: CatalogAction["target"] | null,
  targetId: string
): string | null => {
  if (!actionId) return "Pick an action.";
  if (kind === null) return "Unknown action.";
  if (kind === "other") return "Not explainable here";
  if (kind !== "platform" && !targetId.trim()) return "Pick or paste a target.";
  return null;
};

export type ExplainSectionId = "necessary" | "sufficient" | "blocked_by" | "holds";

export interface ExplainSection {
  id: ExplainSectionId;
  title: string;
  facts: ExplainFact[];
}

export interface ExplainView {
  verdict: "Allowed" | "Denied";
  ring: string;
  admits: string;
  sections: ExplainSection[];
  caveats: string[];
}

/**
 * The result as the card draws it. "Any one of" is shown only when nothing is strictly
 * necessary: with a necessary fact, the sufficient ones are alternatives to a gate that
 * is already named. A section with nothing in it is left out.
 */
export const explainView = (result: ExplainResult): ExplainView => {
  const necessary = result.necessary ?? [];
  const sufficient = result.sufficient ?? [];
  const sections: ExplainSection[] = [
    { id: "necessary", title: "Because", facts: necessary },
    { id: "sufficient", title: "Any one of", facts: necessary.length === 0 ? sufficient : [] },
    { id: "blocked_by", title: "Blocked by", facts: result.blocked_by ?? [] },
    { id: "holds", title: "Holds", facts: result.holds ?? [] }
  ];
  return {
    verdict: result.allowed ? "Allowed" : "Denied",
    ring: result.ring,
    admits: result.admits ?? "",
    sections: sections.filter((s) => s.facts.length > 0),
    caveats: result.caveats ?? []
  };
};
