import type { FeatureFlag, FeatureFlagPatch, Targeting } from "@/services/api/featureFlags";

/** A split totals 100% = 10000 basis points. */
export const TOTAL_BPS = 10_000;

const PERCENT_RE = /^\d{1,3}(\.\d{1,2})?$/;
const UUID_RE = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

export const isUuid = (value: string): boolean => UUID_RE.test(value.trim());

/**
 * "33.33" -> 3333. Blank counts as 0; anything else that is not 0–100 with at most
 * two decimals is `null`. Parsed from the text, not multiplied, so no float drift.
 */
export function percentToBps(text: string): number | null {
  const t = text.trim();
  if (t === "") return 0;
  if (!PERCENT_RE.test(t)) return null;
  const [whole, frac = ""] = t.split(".");
  const bps = Number(whole) * 100 + Number(frac.padEnd(2, "0"));
  return bps <= TOTAL_BPS ? bps : null;
}

/** 3333 -> "33.33", 5000 -> "50". */
export function bpsToPercent(bps: number): string {
  return String(Number((bps / 100).toFixed(2)));
}

/** Sum of the inputs in basis points, or `null` if any input is invalid. */
export function splitTotalBps(percents: Record<string, string>): number | null {
  let total = 0;
  for (const text of Object.values(percents)) {
    const bps = percentToBps(text);
    if (bps === null) return null;
    total += bps;
  }
  return total;
}

export const isSplitValid = (percents: Record<string, string>): boolean =>
  splitTotalBps(percents) === TOTAL_BPS;

/** The "Everyone else" half of the editor, plus the override lists. */
export interface RulesDraft {
  mode: "variant" | "split";
  variant: string;
  /** Percent text per variant, as typed. */
  percents: Record<string, string>;
  orgs: Record<string, string>;
  users: Record<string, string>;
}

export function draftFromFlag(flag: FeatureFlag): RulesDraft {
  const t = flag.targeting;
  const fallthrough = t?.fallthrough;
  const percents: Record<string, string> = {};
  for (const v of flag.variants) percents[v] = "0";
  let variant = flag.default ? (flag.variants[1] ?? flag.variants[0]) : flag.variants[0];
  if (fallthrough?.type === "variant") variant = fallthrough.variant;
  if (fallthrough?.type === "split") {
    for (const [v, bps] of Object.entries(fallthrough.weights)) percents[v] = bpsToPercent(bps);
  }
  return {
    mode: fallthrough?.type === "split" ? "split" : "variant",
    variant,
    percents,
    orgs: { ...t?.orgs },
    users: { ...t?.users }
  };
}

/** The `Targeting` to send. Call only when the draft is valid (`isSplitValid` in split mode). */
export function buildTargeting(flag: FeatureFlag, draft: RulesDraft): Targeting {
  const weights: Record<string, number> = {};
  for (const v of flag.variants) weights[v] = percentToBps(draft.percents[v] ?? "") ?? 0;
  return {
    orgs: draft.orgs,
    users: draft.users,
    fallthrough:
      draft.mode === "split"
        ? { type: "split", weights }
        : { type: "variant", variant: draft.variant },
    ...(flag.targeting?.salt ? { salt: flag.targeting.salt } : {})
  };
}

/**
 * The rules the dialog would send: `undefined` for a global flag (it has none) or while a
 * split does not add up, `null` once the operator chose Clear rules.
 */
export function draftTargeting(
  flag: FeatureFlag,
  draft: RulesDraft,
  cleared: boolean
): Targeting | null | undefined {
  if (!flag.per_org) return undefined;
  if (cleared) return null;
  if (draft.mode === "split" && !isSplitValid(draft.percents)) return undefined;
  const built = buildTargeting(flag, draft);
  // A per-org flag with no stored rules opens on a default draft. Untouched, that draft is
  // not a change: sending it would write a rule set the operator never edited, and turn
  // a plain global answer into rules the moment someone used the dialog as a kill switch.
  const untouched =
    flag.targeting === null &&
    !flag.targeting_error &&
    sameTargeting(built, buildTargeting(flag, draftFromFlag(flag)));
  return untouched ? undefined : built;
}

/**
 * The PATCH the change dialog sends: only what the operator changed, or `null` when
 * nothing did (Save stays disabled). `targeting` is `undefined` when the rules were not
 * edited (a global flag has none), `null` to clear them.
 */
export function patchFor(
  flag: FeatureFlag,
  enabled: boolean,
  targeting: Targeting | null | undefined
): FeatureFlagPatch | null {
  const patch: FeatureFlagPatch = {};
  if (enabled !== flag.enabled) patch.enabled = enabled;
  if (
    targeting !== undefined &&
    (flag.targeting_error !== null || !sameTargeting(targeting, flag.targeting))
  ) {
    patch.targeting = targeting;
  }
  return Object.keys(patch).length === 0 ? null : patch;
}

/**
 * Whether two rule sets serve the same thing. Not `JSON.stringify`: the server's copy and
 * the dialog's draft spell one rule set differently (key order, a split's zero weights),
 * and a textual compare told an operator who changed nothing that Save would serve new
 * rules.
 */
export function sameTargeting(a: Targeting | null, b: Targeting | null): boolean {
  if (a === null || b === null) return a === b;
  return canonical(a) === canonical(b);
}

const byKey = <T>([x]: [string, T], [y]: [string, T]) => (x < y ? -1 : x > y ? 1 : 0);

function canonical(t: Targeting): string {
  const f = t.fallthrough;
  const fall =
    f.type === "variant"
      ? ["variant", f.variant]
      : [
          "split",
          Object.entries(f.weights)
            .filter(([, w]) => w !== 0)
            .sort(byKey)
        ];
  return JSON.stringify([
    Object.entries(t.orgs).sort(byKey),
    Object.entries(t.users).sort(byKey),
    fall,
    t.salt ?? null
  ]);
}

/** What Save will do, in one sentence, read at the moment it matters. */
export function patchSentence(flag: FeatureFlag, patch: FeatureFlagPatch | null): string {
  if (!patch) return "Nothing to save.";
  const off = flag.variants[0] ?? "off";
  const parts: string[] = [];
  if (patch.enabled === false) parts.push(`every org gets ${off}, whatever the rules say`);
  if (patch.enabled === true)
    parts.push(flag.per_org ? "orgs get their rules again" : "it is served on");
  if (patch.targeting !== undefined)
    parts.push(patch.targeting === null ? "the rules are cleared" : "the new rules are served");
  return `Saving applies now: ${parts.join(", and ")}.`;
}

const plural = (n: number, word: string) => `${n} ${word}${n === 1 ? "" : "s"}`;

function fallthroughSummary(flag: FeatureFlag, t: Targeting, hasOverrides: boolean): string {
  const f = t.fallthrough;
  if (f.type === "variant") return hasOverrides ? `rest ${f.variant}` : `Everyone: ${f.variant}`;
  const names = [
    ...flag.variants,
    ...Object.keys(f.weights).filter((v) => !flag.variants.includes(v))
  ];
  // An on/off-style flag reads best as the share that gets the non-control variant.
  if (names.length === 2) {
    const share = f.weights[names[1]] ?? 0;
    if (names[0] === "off" || names[0] === "control") {
      return `${hasOverrides ? "rest " : ""}${bpsToPercent(share)}% ${names[1]}`;
    }
  }
  const nums = names.map((v) => bpsToPercent(f.weights[v] ?? 0)).join("/");
  return `${hasOverrides ? "rest " : ""}${nums} ${names.join("·")}`;
}

/** One short line for the Rules column. */
export function summarizeRules(flag: FeatureFlag): string {
  const t = flag.targeting;
  if (!flag.per_org || !t) return "Global";
  const orgs = Object.keys(t.orgs).length;
  const users = Object.keys(t.users).length;
  const parts: string[] = [];
  if (orgs > 0) parts.push(plural(orgs, "org"));
  if (users > 0) parts.push(plural(users, "user"));
  parts.push(fallthroughSummary(flag, t, parts.length > 0));
  return parts.join(" · ");
}

/** How many named overrides the second line spells out before it says "+N more". */
const NAMED_OVERRIDES = 2;

/**
 * Who the overrides are, by name: "acme: on". A count alone ("1 org") made an operator
 * open the dialog to learn which org a flag was on for — the question the row exists to
 * answer. An org the name lookup does not know (still loading, or deleted) shows its id.
 */
export function namedOverrides(
  flag: FeatureFlag,
  orgName: (id: string) => string | undefined = () => undefined
): string | undefined {
  const t = flag.targeting;
  if (!flag.per_org || !t) return undefined;
  const entries = [
    ...Object.entries(t.orgs).map(([id, v]) => `${orgName(id) ?? id.slice(0, 8)}: ${v}`),
    ...Object.entries(t.users).map(([id, v]) => `user ${id.slice(0, 8)}: ${v}`)
  ];
  if (entries.length === 0) return undefined;
  const shown = entries.slice(0, NAMED_OVERRIDES).join(", ");
  const more = entries.length - NAMED_OVERRIDES;
  return more > 0 ? `${shown} +${more} more` : shown;
}

/** What a flag serves right now, for the list: a lead line and an optional second. */
export interface Serving {
  lead: string;
  detail?: string;
  /** The stored rules can't be served, so everyone gets the off variant. */
  broken?: boolean;
}

/**
 * The read-only state cell. It states what is served, never a control: the list used to
 * carry a live switch per row, one stray click from changing production for every org.
 */
export function servingSummary(
  flag: FeatureFlag,
  orgName?: (id: string) => string | undefined
): Serving {
  const off = flag.variants[0] ?? "off";
  if (flag.targeting_error) {
    return { lead: `Everyone: ${off}`, detail: "Stored rules unreadable", broken: true };
  }
  const rules = flag.per_org && flag.targeting ? summarizeRules(flag) : undefined;
  if (!flag.enabled) {
    return { lead: `Everyone: ${off}`, detail: rules && `Rules kept: ${rules}` };
  }
  if (!rules) return { lead: "Everyone: on" };
  return { lead: rules, detail: namedOverrides(flag, orgName) };
}

/** The server's evaluation reason, in words. */
export function reasonLabel(reason: string, bucket?: number): string {
  switch (reason) {
    case "STATIC":
      return "Global switch";
    case "DISABLED":
      return "Switched off";
    case "TARGETING_MATCH":
      return "Override";
    case "SPLIT":
      return bucket === undefined ? "Split" : `Split, bucket ${bucket}`;
    case "DEFAULT":
      return "Everyone else";
    case "ERROR":
      return "Error: served off";
    default:
      return reason;
  }
}

export interface OrgOption {
  id: string;
  name: string;
}

/** An org id from what was typed: a pasted uuid, or an exact (case-blind) org name. */
export function resolveOrgId(text: string, orgs: OrgOption[]): string | null {
  const t = text.trim();
  if (isUuid(t)) return t.toLowerCase();
  const byName = orgs.filter((o) => o.name.toLowerCase() === t.toLowerCase());
  return byName.length === 1 ? byName[0].id : null;
}

/**
 * Why a typed org name did not resolve. The org list is drained page by page and can
 * fail part way, so a name missing from it is only absent once every page has arrived;
 * before that, or after a failed page, the honest answer is "can't tell yet".
 */
export type OrgMiss = "ambiguous" | "unavailable" | "loading" | "absent";

export function orgMiss(
  text: string,
  orgs: OrgOption[],
  list: { isLoading: boolean; isIncomplete: boolean }
): OrgMiss {
  const t = text.trim().toLowerCase();
  if (orgs.filter((o) => o.name.toLowerCase() === t).length > 1) return "ambiguous";
  if (list.isIncomplete) return "unavailable";
  if (list.isLoading) return "loading";
  return "absent";
}
