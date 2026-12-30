/**
 * What a person gets to read: at most three points, and all the rest with the
 * reason it is not among them.
 *
 * It always finds something to say, so the number is fixed and not the bar: a
 * list of ten is not read before an app goes to a customer.
 */

import type { Claim, Place, Verdict } from "./second-look.js";

/** How many are put in front of a person. */
const AT_MOST = 3;

export interface Point {
  title: string;
  /** Why it is a point for the app's makers, or why not, in one sentence. */
  reason: string;
  /** What was said about it, the clearest first. */
  claims: Claim[];
  /** The places that show it best. */
  shown: Place[];
}

export const nameOf = ({ run, step }: Pick<Place, "run" | "step">): string =>
  `run ${run.number}, step ${step.n}`;

/** One place for each time it was said, the clearest first. */
export const whereSeen = ({ shown, claims }: Point): Place[] =>
  [shown, ...claims.slice(1).map((claim) => claim.shown)].flatMap((places) => places.slice(0, 1));

export interface Sorted {
  points: Point[];
  /** True and the app's own, and not among the first three. */
  more: Point[];
  /** Not on the picture, no fault, or only there because the rows are made up. */
  leftOut: Point[];
}

/** A true claim, and the ids that stand for what it is about: its own, and the one it is the same as. */
interface Judged {
  claim: Claim;
  verdict: Verdict;
  names: string[];
}

/** A claim in its own words, for one that is left out or that nobody looked at again. */
export const asSaid = (claim: Claim, reason: string): Point => ({
  title: claim.point.title,
  reason,
  claims: [claim],
  shown: claim.shown
});

function pointOf(group: Judged[]): Point {
  // The one the others are the same as speaks for all of them.
  const speaker = group.find(({ names: [own, same] }) => own === same) ?? group[0];
  const { claim, verdict } = speaker as Judged;
  const best = verdict.show.flatMap((number) => claim.shown[number - 1] ?? []);
  return {
    title: verdict.headline,
    reason: verdict.reason,
    claims: [claim, ...group.map((one) => one.claim).filter((other) => other !== claim)],
    shown: best.length > 0 ? best : claim.shown
  };
}

/** What more runs met first, then what matters most. */
function byWeight(a: Judged[], b: Judged[]): number {
  const runs = (group: Judged[]) => new Set(group.map(({ claim }) => claim.run)).size;
  const matters = (group: Judged[]) => Math.max(...group.map(({ verdict }) => verdict.matters));
  return runs(b) - runs(a) || matters(b) - matters(a);
}

export function sorted(claims: Claim[], verdicts: Verdict[]): Sorted {
  const groups: Judged[][] = [];
  const leftOut: Point[] = [];
  for (const claim of claims) {
    const verdict = verdicts.find(({ id }) => id === claim.id);
    if (!verdict?.on_picture || verdict.cause !== "the app") {
      leftOut.push(asSaid(claim, verdict?.reason ?? "The second look did not get to it."));
      continue;
    }
    const same = claims.find(({ id }) => id === verdict.same_as) ?? claim;
    const judged = { claim, verdict, names: [claim.id, same.id] };
    const isAbout = ({ names }: Judged) => names.some((name) => judged.names.includes(name));
    const group = groups.find((others) => others.some(isAbout));
    if (group) group.push(judged);
    else groups.push([judged]);
  }
  const points = groups.sort(byWeight).map(pointOf);
  return { points: points.slice(0, AT_MOST), more: points.slice(AT_MOST), leftOut };
}
