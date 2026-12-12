/**
 * What refuses a move to production, by the way production moves — the list the
 * "Publishing & CI" panel prints, kept as data so the claim it makes is tested rather
 * than typed into JSX.
 *
 * Production moves three ways an operator reaches from here: Promote to production
 * (also `oxyc promote`), a promoting publish (`oxyc publish --promote`, which CI may
 * send), and a rollback (also `oxyc rollback`). Each runs the blockers in
 * `crates/custom-apps/api/src/publish/custom_apps_promote/blockers.rs`; a promoting publish
 * runs them before anything of it lands (`custom_apps_publish/production_gate.rs`).
 * Two rows differ by path, and both on purpose — a rollback is the emergency path:
 * it only warns about an unset required secret, and the second-person rule applies
 * to it only when its target is a build production never served (the console's
 * rollback takes any build staging served, which would otherwise be a promote by
 * another name).
 *
 * With the org's `promote_checks_gate` flag on, a build's checks hold a promote too:
 * three more rows, from which a rollback is exempt outright, and which a written
 * reason clears (`override_checks`). Their words for the promote confirm live here as
 * well, so the panel's list and the confirm's callouts say one thing.
 */

import { CHANGES_NOT_SEEN, CHECKS_NOT_PASSED, CHECKS_RUNNING } from "@/types/appPromote";

export type ProductionPath = "promote" | "promoting_publish" | "rollback";

export interface ProductionGate {
  /** The blocker's code, as the server's plan and refusals name it. */
  code: string;
  /** Completes "refuses a build that …". */
  refuses: string;
  /** The paths it refuses on. */
  refusesOn: ProductionPath[];
  /** Paths where it is only a warning, said beside the row. */
  warnsOn?: ProductionPath[];
  /** A rollback never meets it, whichever build it goes back to. */
  rollbackExempt?: boolean;
}

/** The app's checks gate, as far as this list reads it. */
export interface ChecksGate {
  seen_required: boolean;
}

const EVERY_PATH: ProductionPath[] = ["promote", "promoting_publish", "rollback"];
const PROMOTES: ProductionPath[] = ["promote", "promoting_publish"];

/** Every gate, in the order the server lists its blockers; the second-person one only while the
 *  app's rule is on, the checks' only while the org's gate is (`checks` not null). */
export function productionGates(
  requireSecondPerson: boolean,
  checks: ChecksGate | null = null
): ProductionGate[] {
  const gates: ProductionGate[] = [
    {
      code: "staging_never_served",
      refuses: "staging never served (a promoting publish serves it on staging first)",
      refusesOn: EVERY_PATH
    },
    { code: "validation_not_passed", refuses: "has not passed validation", refusesOn: EVERY_PATH },
    {
      code: "required_secrets_unset",
      refuses: "declares a required secret production has no value for",
      refusesOn: PROMOTES,
      warnsOn: ["rollback"]
    },
    {
      code: "schedule_removal_unconfirmed",
      refuses: "would retire a schedule nobody confirmed (--remove-schedule <function>)",
      refusesOn: EVERY_PATH
    }
  ];
  if (requireSecondPerson) {
    gates.push({
      code: "same_person_promote",
      refuses: "the person promoting it published — the same user, CI workflow or token",
      refusesOn: PROMOTES
    });
  }
  if (checks) {
    const held = { refusesOn: PROMOTES, rollbackExempt: true };
    gates.push({
      code: CHECKS_NOT_PASSED,
      refuses: "has a required check that did not pass",
      ...held
    });
    gates.push({ code: CHECKS_RUNNING, refuses: "has a required check still running", ...held });
    if (checks.seen_required) {
      gates.push({
        code: CHANGES_NOT_SEEN,
        refuses: "changes screens nobody has marked seen",
        ...held
      });
    }
  }
  return gates;
}

/** The codes that refuse a move along `path`. */
export function gatesFor(
  path: ProductionPath,
  requireSecondPerson: boolean,
  checks: ChecksGate | null = null
): string[] {
  return productionGates(requireSecondPerson, checks)
    .filter((gate) => gate.refusesOn.includes(path))
    .map((gate) => gate.code);
}

/** One list item: the gate, and where it does not refuse. */
export function gateLine(gate: ProductionGate): string {
  if (gate.rollbackExempt) return `${gate.refuses} (a rollback is exempt)`;
  if (gate.warnsOn?.includes("rollback")) return `${gate.refuses} (a rollback only warns)`;
  if (!gate.refusesOn.includes("rollback")) {
    return `${gate.refuses} (a rollback only to a build production never served)`;
  }
  return gate.refuses;
}

/** What the second-person rule does, said for the state it is in. */
export function secondPersonConsequence(on: boolean): string {
  return on
    ? "On: production refuses a promote by whoever published the build. A promoting publish (--promote) is refused every time — CI publishes to staging and someone else promotes. A rollback to a build production served before stays open to anyone, for emergencies; its publisher's rollback to one production never served is refused like a promote."
    : "Off: whoever published a build may promote it, and oxyc publish --promote moves production straight from CI. Turn on to have a second person promote every build.";
}

const several = (names: readonly string[], one: string, many: string) =>
  names.length > 1 ? many : one;

/**
 * A check blocker in the promote confirm: a few words, then what they are about (the
 * checks by label, or how many screens changed). `null` for any other code, which the
 * confirm says in the server's own words.
 */
export function checkBlockerLine(code: string, about: readonly string[]): string | null {
  const tail = about.length ? `: ${about.join(", ")}` : "";
  switch (code) {
    case CHECKS_NOT_PASSED:
      return `${several(about, "Required check", "Required checks")} did not pass${tail}`;
    case CHECKS_RUNNING:
      return `${several(about, "Required check", "Required checks")} still running${tail}`;
    case CHANGES_NOT_SEEN:
      return `Nobody has seen what changed${tail}`;
    default:
      return null;
  }
}

/** The title of the step that promotes past them, by the gravest blocker standing. */
export function overrideTitle(codes: readonly string[]): string {
  if (codes.includes(CHECKS_NOT_PASSED)) return "Promote past a failed check";
  if (codes.includes(CHECKS_RUNNING)) return "Promote past a running check";
  return "Promote past unseen changes";
}
