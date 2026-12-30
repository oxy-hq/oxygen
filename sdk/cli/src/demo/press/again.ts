/**
 * What was seen on a walk through an app is looked for once more, in an app that
 * was just opened and by the way that is told. A fault that does not come again
 * is told with those words, and what is none, or may be none, is not told then.
 */

import { join } from "node:path";
import type { Hand, Step } from "./hand.js";
import { judge, type Note } from "./judge.js";

/** From opening a screen to a press on it. `at` is where the page was when it came to that. */
export type Way = { screen: string; isPhone: boolean; steps: Step[]; at?: string };

/** What came at the end of a way, and the ways that may show it once more. */
export type Seen = Note & { ways: Way[] };

/**
 * The same as it is told, and what was left out: `/orders on a phone`; `Edit`,
 * `Quantity = 12`, `Save`; what came; why that is no fault, or that it may be
 * meant; the page after it.
 */
export type Found = Pick<Note, "why" | "isDoubt"> & {
  place: string;
  way: string[];
  what?: string;
  picture?: string;
};

const saysOf = ({ control: { name }, value }: Step): string =>
  value === undefined ? name : `${name} = ${value}`;

export const told = ({ screen, isPhone, steps }: Way): Found => ({
  place: `/${screen}${isPhone ? " on a phone" : ""}`,
  way: steps.length > 0 ? steps.map(saysOf) : ["just by opening it"]
});

/**
 * The ways that may show it once more, the shortest first: what led there; with
 * all that was chosen and typed before; and, for a fault, the last 25 things
 * that were done, whatever they were.
 */
export function waysTo(way: Way, done: Step[], { why }: Note): Way[] {
  // What works in an app that was just opened is no dead button.
  if (why?.startsWith("nothing")) return [way];
  const isSet = ({ control }: Step) => /field|box|tab/.test(control.kind);
  const isSame = (one: Step) => (other: Step) => one.control.key === other.control.key;
  const set = done.filter((step) => isSet(step) || way.steps.some(isSame(step)));
  // Of what was set more than once only the last counts.
  const lasting = (steps: Step[]) =>
    steps.filter((one, at) => !isSet(one) || !steps.slice(at + 1).some(isSame(one)));
  // What was set on another tab, before the way began, has less to do with it.
  const since = way.steps[1] ? set.slice(set.findIndex(isSame(way.steps[0] as Step))) : set;
  const all = [way.steps, since, ...(why ? [] : [done.slice(-25)])];
  return all.map((steps) => ({ ...way, steps: lasting(steps) }));
}

/** Go `way` until what `key` stands for comes again. A fault may come sooner than it did. */
async function look(hand: Hand, way: Way, key: string): Promise<Found | undefined> {
  let came = await hand.open(way.screen, way.isPhone);
  for (const next of [...way.steps, undefined]) {
    const note = judge(came).find((one) => one.key === key);
    if (note && (!next || !note.why)) {
      const { what, why, isDoubt } = note;
      return { ...told({ ...way, steps: hand.done }), what, why, isDoubt };
    }
    const here = next && (await hand.find(next.control));
    // What is not there is not needed, or the way is none.
    if (!here || here.off || here.chosen) continue;
    came = await hand.use(here, next.value);
  }
  return undefined;
}

const ONCE = "(It came once, and not again in an app that was just opened.)";

/** Look for each of `seen` once more. Pictures of what does not work go to `folder`. */
export async function lookAgain(hand: Hand, seen: Seen[], folder: string): Promise<Found[]> {
  const all: Found[] = [];
  for (const { key, why, isDoubt, what, ways } of seen) {
    let found: Found | undefined;
    for (const way of ways) found ??= await look(hand, way, key).catch(() => undefined);
    // What is no fault, or may be none, and does not come this way, is not so.
    const isSure = !why && !isDoubt;
    if (!found && isSure && ways[0]) found = { ...told(ways[0]), what: `${what} ${ONCE}` };
    if (found) all.push(found);
    if (!found || found.why) continue;
    const path = join(folder, `press-${all.length}.png`);
    const shoot = async () => hand.page.screenshot({ path, timeout: 5_000 }).then(() => path);
    found.picture = await shoot().catch(() => undefined);
  }
  return all;
}
